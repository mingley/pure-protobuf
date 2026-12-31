//! Build slots from a frame that `canonical::verify` accepted.
//!
//! Every tag, length, integer and string in the frame has been checked.
//! Fields arrive in order, singular fields occur at most once and repeated
//! fields are contiguous. The target is fresh, so nothing is replaced and
//! an array can be finished before its slot is published. Positions are
//! still checked against the frame. A field that does not match the schema
//! ends the build with `None`.
//!
//! Values are written straight into their slots. Returning a `FieldKind`
//! writes its tag and payload separately and then copies both with one wide
//! load. That load cannot use either pending store, so it waits for both.

use super::super::cursor::{self, Cursor, Input};
use super::super::layout::{Deferred, EAGER_CHILD, INLINE_BYTES, InlineBytes, retains_frame};
use super::super::mini_table::{Kind, MiniTable, Slot};
use super::strings::parse_byte_run;
use super::{
    DecodeContext, FieldKind, FieldType, MiniTablePtr, MsgData, WIRE_EGROUP, decode_field,
    decode_varint, decode_zigzag32, decode_zigzag64,
};
use crate::runtime::{
    Arena, ByteRun, RawArrayInner, byte_run::ArrayItems, canonical, list::Slots, usage,
};
use std::sync::Arc;

pub(super) fn build(
    data: *mut MsgData,
    input: Input<'_>,
    context: &mut DecodeContext<'_>,
) -> Option<()> {
    let end = message::<false>(data, input, 0, context, 0)?;
    input.is_end(end).then_some(())
}

/// As above, for input that nothing has checked yet. Anything unusual ends
/// the build, so this accepts what `canonical::verify` does.
pub(super) fn check(
    data: *mut MsgData,
    input: Input<'_>,
    context: &mut DecodeContext<'_>,
) -> Option<()> {
    let end = message::<true>(data, input, 0, context, 0)?;
    input.is_end(end).then_some(())
}

/// Build one message and return the position after it, as for verification.
/// With `CHECK`, also do what verification does.
fn message<'a, const CHECK: bool>(
    data: *mut MsgData,
    input: Input<'a>,
    group: u32,
    context: &mut DecodeContext<'_>,
    depth: u32,
) -> Option<Cursor<'a>> {
    // SAFETY: the caller owns this fresh message. Its linked table was used
    // to verify the frame and outlives it.
    let table: &MiniTable = unsafe { (*data).mt.0.as_ref() }?;
    let plan = table.slots()?;
    // Windows into the frame are counted here and claimed together below.
    let frame = context.frame.filter(|_| input.len() > INLINE_BYTES);
    let (base, size) = frame.map_or((0, 0), |f| (f.as_ptr().addr(), f.len()));
    let mut windows = 0;
    // SAFETY: as above. This borrow ends before the message is used again.
    let mut slots = unsafe { (*data).slots.as_mut_ptr_range() };
    let mut at = input.start();
    let mut minimum = 1;
    let mut required = if CHECK { table.required_count()? } else { 0 };
    let end = loop {
        if !input.is_before_end(at) {
            break (group == 0 && required == 0).then_some(at)?;
        }
        let start = at;
        // SAFETY: tags are only read inside a window here.
        let short = input.has_window(at).then(|| unsafe { at.tag() }).flatten();
        let (tag, value) = match short {
            Some(tag) => tag,
            None => long_tag(input, at)?,
        };
        let slot = match plan.get((tag >> 3) as usize) {
            Some(&slot) if slot.accepts(tag) => slot,
            _ if tag & 7 == WIRE_EGROUP => {
                break (group != 0 && tag >> 3 == group && required == 0).then_some(value)?;
            }
            _ => table.check(tag >> 3, tag & 7)?,
        };
        if CHECK {
            let number = tag >> 3;
            // Absent fields accept wire type seven, and have no slot.
            if number < minimum || tag & 7 == 7 {
                return None;
            }
            minimum = number + u32::from(!slot.repeats());
            required = required.checked_sub(slot.required_unit())?;
        }
        let index = slot.index();
        // SAFETY: both pointers delimit this message's slots.
        if index as isize >= unsafe { slots.end.offset_from(slots.start) } {
            // SAFETY: no borrow of the message or its slots is live.
            slots = unsafe { grow(data, index, table, context) };
        }
        // SAFETY: the index is inside the slots. Nothing below moves them
        // or borrows the whole message before this pointer is used, except
        // for the generic reader, which refreshes it.
        let target = unsafe { slots.start.add(index) };
        at = match slot.kind() {
            Kind::Bool | Kind::I32 | Kind::U32 | Kind::Wide | Kind::Fixed32 | Kind::Fixed64 => {
                if slot.repeats() {
                    let (items, next) =
                        scalars::<CHECK>(slot.ty(), start, value, input, context.arena)?;
                    let array = context.arena.place_array(|| items.into());
                    // SAFETY: the target slot is writable.
                    unsafe { target.write(FieldKind::Repeated(array)) };
                    next
                } else {
                    // SAFETY: the target slot is writable.
                    let next = unsafe { scalar::<CHECK>(slot.ty(), value, input, target)? };
                    if CHECK && slot.implicit() {
                        let (bytes, _) = input.split(value, next.addr() - value.addr())?;
                        let zero = match slot.kind() {
                            // A varint that ends in zero is zero or padded.
                            Kind::Fixed32 | Kind::Fixed64 => bytes.iter().all(|&b| b == 0),
                            _ => bytes.last() == Some(&0),
                        };
                        if zero {
                            return None;
                        }
                    }
                    next
                }
            }
            Kind::Data | Kind::Text => {
                if slot.repeats() {
                    let (array, next) = strings(
                        tag >> 3,
                        start,
                        value,
                        input,
                        context,
                        CHECK && matches!(slot.kind(), Kind::Text),
                    )?;
                    // SAFETY: the target slot is writable.
                    unsafe { target.write(FieldKind::Repeated(array)) };
                    next
                } else {
                    let (bytes, next) = payload(input, value)?;
                    if CHECK
                        && (slot.implicit() && bytes.is_empty()
                            || matches!(slot.kind(), Kind::Text) && !is_text(bytes))
                    {
                        return None;
                    }
                    if bytes.len() <= INLINE_BYTES {
                        let inline = if input.has_window(value) {
                            // SAFETY: a window follows the length's start.
                            // Shift its one byte out of the block.
                            InlineBytes::from_block(unsafe { value.wide() } >> 8, bytes.len())
                        } else {
                            InlineBytes::new(bytes)
                        };
                        // SAFETY: the target slot is writable.
                        unsafe { target.write(FieldKind::Inline(inline)) };
                    } else if frame.is_some() && retains_frame(size, bytes.len()) {
                        windows += 1;
                        // A window records where its length prefix starts.
                        // Verified frames are limited to u32 offsets.
                        let index = (value.addr() - base) as u32;
                        // SAFETY: the target slot is writable.
                        unsafe { target.write(FieldKind::ByteIndex { owner: base, index }) };
                    } else {
                        // SAFETY: only the string owners are borrowed. The
                        // target slot is a different part of the message.
                        unsafe {
                            let owners = &mut (*data).strs;
                            target.write(owners.insert(index as u32, Arc::from(bytes)));
                        }
                    }
                    next
                }
            }
            Kind::Child | Kind::Group if !table.fields[index].is_map => {
                let sub = table.fields[index].sub;
                let depth = super::descend(depth).ok()?;
                let (first, mut next) =
                    child::<CHECK>(sub, slot, tag >> 3, input, value, context, depth)?;
                let value = if slot.repeats() {
                    let mut items = context.arena.list_slots();
                    items.push(FieldKind::Msg(first));
                    while let Some(value) = same_tag(input, start, value, next) {
                        let (item, after) =
                            child::<CHECK>(sub, slot, tag >> 3, input, value, context, depth)?;
                        items.push(FieldKind::Msg(item));
                        next = after;
                    }
                    FieldKind::Repeated(context.arena.place_array(|| items.into()))
                } else {
                    FieldKind::Msg(first)
                };
                // SAFETY: the target slot is writable. Children have their
                // own storage.
                unsafe { target.write(value) };
                next
            }
            Kind::Invalid => return None,
            _ => {
                // Maps and packed values use the ordinary field reader.
                let field = &table.fields[index];
                let bytes = input.rest(value);
                let mut pos = 0;
                if CHECK {
                    if field.is_map {
                        // SAFETY: linked tables outlive every message.
                        let entry = unsafe { field.sub.0.as_ref() }?;
                        let depth = super::descend(depth).ok()?;
                        let budget = context.budget.checked_sub(depth)?;
                        canonical::check_maps(entry, tag >> 3, bytes, budget)?;
                    } else {
                        canonical::check_packed(field, canonical::length(bytes)?.0)?;
                    }
                }
                decode_field(data, index, field, bytes, &mut pos, tag & 7, context, depth).ok()?;
                // SAFETY: the reader is done with the message.
                slots = unsafe { (*data).slots.as_mut_ptr_range() };
                input.split(value, pos)?.1
            }
        };
    };
    if let (Some(frame), 1..) = (frame, windows) {
        // SAFETY: the message is not borrowed. All windows were checked to
        // be inside this frame.
        unsafe { &mut (*data).strs }.share(frame, windows);
    }
    Some(end)
}

#[inline(always)]
fn is_text(bytes: &[u8]) -> bool {
    bytes.is_ascii() || simdutf8::basic::from_utf8(bytes).is_ok()
}

#[inline(never)]
fn strings<'a>(
    number: u32,
    start: Cursor<'a>,
    value: Cursor<'a>,
    input: Input<'a>,
    context: &mut DecodeContext<'_>,
    text: bool,
) -> Option<(*const RawArrayInner, Cursor<'a>)> {
    // Most runs hold one to three short values.
    if context.frame.is_some() {
        let mut ranges = [const { 0u8..0u8 }; 3];
        let mut at = value;
        for n in 0..=ranges.len() {
            let (bytes, next) = payload(input, at)?;
            if text && !is_text(bytes) {
                return None;
            }
            let end = next.addr() - start.addr();
            if n == ranges.len() || end > usize::from(u8::MAX) {
                break;
            }
            ranges[n] = (end - bytes.len()) as u8..end as u8;
            match same_tag(input, start, value, next) {
                Some(more) => at = more,
                None => {
                    let (wire, _) = input.split(start, end)?;
                    let frame = context.frame.filter(|f| retains_frame(f.len(), wire.len()));
                    let Some(frame) = frame else { break };
                    let frame = context
                        .shared
                        .get_or_insert_with(|| Arc::new(Arc::clone(frame)));
                    let array = context
                        .arena
                        .place_array(|| ArrayItems::parsed(ByteRun::window(wire, ranges, frame)));
                    return Some((array, next));
                }
            }
        }
    }
    let bytes = input.rest(start);
    let mut pos = value.addr() - start.addr();
    let mut run = ByteRun::EMPTY;
    let (result, any) = parse_byte_run(number, bytes, &mut pos, text, &mut run);
    result.ok()?;
    let items = if any {
        ArrayItems::parsed(run)
    } else {
        ArrayItems::default()
    };
    let array = context.arena.alloc_array_storage(items);
    Some((array, input.split(start, pos)?.1))
}

/// # Safety
/// The message must be live, belong to the context's arena and not be
/// borrowed.
#[cold]
#[inline(never)]
unsafe fn grow(
    data: *mut MsgData,
    index: usize,
    table: &MiniTable,
    context: &DecodeContext<'_>,
) -> std::ops::Range<*mut FieldKind> {
    // SAFETY: guaranteed by the caller.
    let slots = unsafe { &mut (*data).slots };
    context.arena.reserve_slots(slots, table.fields.len());
    if index >= slots.len() {
        slots.grow(index, table.fields.len());
    }
    slots.as_mut_ptr_range()
}

#[cold]
#[inline(never)]
fn long_tag<'a>(input: Input<'a>, at: Cursor<'a>) -> Option<(u32, Cursor<'a>)> {
    let rest = input.rest(at);
    let (number, wire, value) = canonical::next(rest)?;
    let width = rest.len() - value.len();
    Some((number << 3 | wire, input.split(at, width)?.1))
}

// The position after another copy of the tag between `start` and `value`.
#[inline(always)]
fn same_tag<'a>(
    input: Input<'a>,
    start: Cursor<'a>,
    value: Cursor<'a>,
    at: Cursor<'a>,
) -> Option<Cursor<'a>> {
    let width = value.addr() - start.addr();
    let (tag, _) = input.split(start, width)?;
    let (next, after) = input.split(at, width)?;
    (tag == next).then_some(after)
}

#[inline(always)]
fn payload<'a>(input: Input<'a>, at: Cursor<'a>) -> Option<(&'a [u8], Cursor<'a>)> {
    let (first, next) = input.split(at, 1)?;
    if first[0] < 128 {
        return input.split(next, usize::from(first[0]));
    }
    long_payload(input, at)
}

#[inline(never)]
fn long_payload<'a>(input: Input<'a>, at: Cursor<'a>) -> Option<(&'a [u8], Cursor<'a>)> {
    let rest = input.rest(at);
    let (bytes, after) = canonical::length(rest)?;
    Some((bytes, input.split(at, rest.len() - after.len())?.1))
}

fn child<'a, const CHECK: bool>(
    table: MiniTablePtr,
    slot: Slot,
    number: u32,
    input: Input<'a>,
    at: Cursor<'a>,
    context: &mut DecodeContext<'_>,
    depth: u32,
) -> Option<(*mut MsgData, Cursor<'a>)> {
    if matches!(slot.kind(), Kind::Group) {
        let data = context.arena.alloc_msg_with_slots(table);
        let end = message::<CHECK>(data, input.starting(at), number, context, depth)?;
        return Some((data, end));
    }
    let (bytes, next) = payload(input, at)?;
    if let Some(frame) = context
        .frame
        .filter(|_| bytes.len() > EAGER_CHILD && !(CHECK && usage::wants_slots(table)))
    {
        let start = bytes.as_ptr().addr() - frame.as_ptr().addr();
        let budget = context.budget.checked_sub(depth)?;
        if CHECK {
            // SAFETY: linked tables outlive every message.
            canonical::message(unsafe { table.0.as_ref() }?, bytes, 0, budget)?;
        } else {
            usage::deferred(table);
        }
        let part = || Deferred::part(table, frame, start..start + bytes.len(), budget);
        return Some((context.arena.alloc_deferred(table, part), next));
    }
    let data = context.arena.alloc_msg_with_slots(table);
    // A cursor made from the payload could not read ahead past its end.
    let prefix = next.addr() - at.addr() - bytes.len();
    let (_, start) = input.split(at, prefix)?;
    let (value, _) = input.child(start, bytes.len())?;
    let end = message::<CHECK>(data, value, 0, context, depth)?;
    value.is_end(end).then_some((data, next))
}

#[inline(always)]
fn varint<'a, const CHECK: bool>(input: Input<'a>, at: Cursor<'a>) -> Option<(u64, Cursor<'a>)> {
    if input.has_window(at) {
        // SAFETY: a varint has at most ten bytes, all inside the window.
        unsafe {
            let first = at.byte();
            if first < 128 {
                return Some((u64::from(first), at.add(1)));
            }
            let word = at.word();
            if let Some(width) = cursor::varint_width(word) {
                return Some((cursor::varint_value(word, width), at.add(width)));
            }
            // Eight bytes hold 56 bits. One or two more bytes follow.
            let low = cursor::varint_value(word, 8);
            let tail = u64::from(at.add(8).pair());
            let more = tail >> 7 & 1;
            if CHECK && more != 0 && tail >> 8 != 1 {
                return None;
            }
            let high = (tail & 127) | ((tail >> 8 & more) << 7);
            return Some((low | high << 56, at.add(9 + more as usize)));
        }
    }
    long_varint(input, at)
}

#[inline(never)]
fn long_varint<'a>(input: Input<'a>, at: Cursor<'a>) -> Option<(u64, Cursor<'a>)> {
    let mut pos = 0;
    let value = decode_varint(input.rest(at), &mut pos).ok()?;
    Some((value, input.split(at, pos)?.1))
}

/// Decode one scalar straight into its slot.
///
/// # Safety
/// `slot` must be valid for writes. Its previous value is not dropped.
#[inline(always)]
unsafe fn scalar<'a, const CHECK: bool>(
    ty: FieldType,
    at: Cursor<'a>,
    input: Input<'a>,
    slot: *mut FieldKind,
) -> Option<Cursor<'a>> {
    macro_rules! put {
        ($kind:ident, $value:expr) => {
            // SAFETY: the caller supplies a writable slot.
            unsafe { slot.write(FieldKind::$kind($value)) }
        };
    }
    if matches!(
        ty,
        FieldType::Fixed32
            | FieldType::SFixed32
            | FieldType::Float
            | FieldType::Fixed64
            | FieldType::SFixed64
            | FieldType::Double
    ) {
        if matches!(
            ty,
            FieldType::Fixed32 | FieldType::SFixed32 | FieldType::Float
        ) {
            let (bytes, next) = input.split(at, 4)?;
            let bits = u32::from_le_bytes(*bytes.first_chunk()?);
            if ty == FieldType::Float {
                put!(F32, f32::from_bits(bits));
            } else {
                put!(U32, bits);
            }
            return Some(next);
        }
        let (bytes, next) = input.split(at, 8)?;
        let bits = u64::from_le_bytes(*bytes.first_chunk()?);
        if ty == FieldType::Double {
            put!(F64, f64::from_bits(bits));
        } else {
            put!(U64, bits);
        }
        return Some(next);
    }
    let (value, next) = varint::<CHECK>(input, at)?;
    match ty {
        FieldType::Int32 | FieldType::Enum => put!(I32, value as i32),
        FieldType::Int64 => put!(I64, value as i64),
        FieldType::UInt32 => put!(U32, value as u32),
        FieldType::UInt64 => put!(U64, value),
        FieldType::SInt32 => put!(I32, decode_zigzag32(value)),
        FieldType::SInt64 => put!(I64, decode_zigzag64(value)),
        FieldType::Bool => put!(Bool, value != 0),
        _ => return None,
    }
    Some(next)
}

#[inline(never)]
fn scalars<'a, const CHECK: bool>(
    ty: FieldType,
    start: Cursor<'a>,
    value: Cursor<'a>,
    input: Input<'a>,
    arena: &Arena,
) -> Option<(Slots, Cursor<'a>)> {
    let mut items = arena.list_slots();
    let mut at = value;
    loop {
        // SAFETY: the next slot is initialized before it is counted.
        unsafe {
            at = scalar::<CHECK>(ty, at, input, items.next().as_ptr())?;
            items.added();
        }
        match same_tag(input, start, value, at) {
            Some(next) => at = next,
            None => return Some((items, at)),
        }
    }
}
