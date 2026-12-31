//! Check that decoding and re-encoding this frame will preserve its bytes.
//! A miss always falls back to the ordinary reader.
use super::mini_table::Kind;
use super::short::Short;
use super::{FieldType, MiniField, MiniTable, MiniTablePtr};
use crate::wire::{WIRE_EGROUP, WIRE_LEN, decode_tag, read_len_bytes};

use std::mem::{ManuallyDrop, MaybeUninit};
use std::sync::Arc;

// A tag of one byte would leave the rest of the value to be copied from the
// next byte on. See `Short`.
#[derive(Debug)]
#[repr(u64)]
pub(super) enum Frame {
    Inline(Short) = 0,
    Shared {
        field: u16,
        start: u8,
        buf: Arc<[u8]>,
    },
    #[allow(dead_code, reason = "written in place as a `RunFrame`")]
    Repeated {
        field: u16,
        run: super::ByteRun,
    } = 2,
}

/// A wire that holds [`Frame::Repeated`], for writing each part in place.
#[repr(C)]
struct RunFrame {
    tag: u64,
    field: u16,
    run: super::ByteRun,
}

// The other variants use tags one below, so `Some` adds nothing to a frame.
const _: () = {
    #[repr(C)]
    union Place {
        parts: ManuallyDrop<RunFrame>,
        wire: ManuallyDrop<Option<Frame>>,
    }
    assert!(size_of::<RunFrame>() <= size_of::<Option<Frame>>());
    let frame = RunFrame {
        tag: 2,
        field: 7,
        run: super::ByteRun::EMPTY,
    };
    // SAFETY: a frame with this representation is laid out like a C struct
    // of its tag and the variant's fields. The assertion checks the option.
    let wire = unsafe {
        let parts = ManuallyDrop::new(frame);
        ManuallyDrop::into_inner(Place { parts }.wire)
    };
    assert!(matches!(&wire, Some(Frame::Repeated { field: 7, run }) if run.is_blank()));
    std::mem::forget(wire);
};

/// The parsed frame of a message.
///
/// The unused tags of a visible `Option` would be used for the variants of
/// any type around it, such as the `Err` of a parse result. Taking the
/// message out of that result copies everything after the tag, one byte off
/// from the way it was written, and has to wait for all of it.
#[repr(transparent)]
pub(super) struct Wire(MaybeUninit<Option<Frame>>);

impl Wire {
    #[inline(always)]
    pub(super) fn new(frame: Option<Frame>) -> Self {
        Self(MaybeUninit::new(frame))
    }

    /// Write a new frame where it will stay.
    #[inline(always)]
    fn keep(&mut self, frame: Option<Frame>) {
        if self.is_some() {
            **self = None;
        }
        // The previous value was dropped, or owns nothing.
        self.0.write(frame);
    }

    /// Keep these bytes, of which an only field's value begins at `start`.
    #[inline(always)]
    fn keep_bytes(&mut self, bytes: &[u8], field: u16, start: usize) {
        let start = start as u8;
        if let Some(short) = Short::new(bytes, field, start) {
            self.keep(Some(Frame::Inline(short)));
        } else {
            let buf = Arc::from(bytes);
            self.keep(Some(Frame::Shared { field, start, buf }));
        }
    }

    /// Keep the run that `fill` writes, if it accepts the input.
    #[inline(always)]
    fn keep_run(
        &mut self,
        field: u16,
        fill: impl FnOnce(&mut super::ByteRun) -> Option<bool>,
    ) -> Option<bool> {
        if self.is_some() {
            **self = None;
        }
        // The tag and field in one store, as they will be copied.
        const HEAD: usize = std::mem::offset_of!(RunFrame, run);
        let mut head = [0; HEAD];
        // Each part keeps the byte order of the machine.
        let words = u128::from(2_u64.to_le()) | u128::from(field.to_le()) << 64;
        head.copy_from_slice(&words.to_le_bytes()[..HEAD]);
        let to = self.0.as_mut_ptr().cast::<RunFrame>();
        // SAFETY: the place is as large as a run frame, and its previous
        // value owns nothing. The run is initialized before it is borrowed.
        let run = unsafe {
            to.cast::<[u8; HEAD]>().write(head);
            (&raw mut (*to).run).write(super::ByteRun::EMPTY);
            &mut (*to).run
        };
        let kept = fill(run);
        if kept != Some(true) {
            **self = None;
        }
        kept
    }
}

impl std::ops::Deref for Wire {
    type Target = Option<Frame>;

    #[inline(always)]
    fn deref(&self) -> &Option<Frame> {
        // SAFETY: always initialized.
        unsafe { self.0.assume_init_ref() }
    }
}

impl std::ops::DerefMut for Wire {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Option<Frame> {
        // SAFETY: always initialized.
        unsafe { self.0.assume_init_mut() }
    }
}

impl Drop for Wire {
    #[inline(always)]
    fn drop(&mut self) {
        // SAFETY: initialized, and dropped only here.
        unsafe { self.0.assume_init_drop() }
    }
}

impl std::fmt::Debug for Wire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

impl Clone for Frame {
    // Out of line, the result is written to the stack in pieces and then
    // copied with wide loads that have to wait for them.
    #[inline(always)]
    fn clone(&self) -> Self {
        match self {
            Self::Inline(short) => Self::Inline(short.clone()),
            Self::Shared { field, start, buf } => Self::Shared {
                field: *field,
                start: *start,
                buf: Arc::clone(buf),
            },
            Self::Repeated { field, run } => Self::Repeated {
                field: *field,
                run: run.clone(),
            },
        }
    }
}

impl Frame {
    #[inline]
    pub(super) fn new(bytes: &[u8], field: u16, start: u8) -> Self {
        if let Some(short) = Short::new(bytes, field, start) {
            return Self::Inline(short);
        }
        Self::Shared {
            field,
            start,
            buf: Arc::from(bytes),
        }
    }
    #[inline]
    pub(super) fn bytes(&self) -> &[u8] {
        match self {
            Self::Inline(short) => short.bytes(),
            Self::Shared { buf, .. } => buf,
            // Only a run of canonical records for this field enters a frame.
            Self::Repeated { run, .. } => run.storage(),
        }
    }
    /// The allocation behind a longer frame.
    #[inline]
    pub(super) fn shared(&self) -> Option<&Arc<[u8]>> {
        match self {
            Self::Shared { buf, .. } => Some(buf),
            _ => None,
        }
    }
    #[inline]
    pub(super) fn is_only(&self, index: u32) -> Option<bool> {
        let field = match self {
            Self::Inline(short) => short.field(),
            Self::Shared { field, .. } | Self::Repeated { field, .. } => *field,
        };
        (field != u16::MAX).then_some(u32::from(field) == index)
    }
}

/// Keep `bytes` in `wire`, which belongs to a new message, if they pass.
#[inline]
pub(super) fn verify(table: MiniTablePtr, bytes: &[u8], wire: &mut Wire) -> Option<()> {
    if bytes.len() > u32::MAX as usize {
        return None;
    }
    // SAFETY: the associated generated type supplies a linked, static table.
    let table = unsafe { table.0.as_ref() }?;
    if table.required_count()? == 0 {
        let Some(&tag) = bytes.first() else {
            wire.keep_bytes(&[], u16::MAX, 0);
            return Some(());
        };
        if tag & 0x87 == 2 {
            let number = u32::from(tag >> 3);
            let slot = table.check(number, 2)?;
            if matches!(slot.kind(), Kind::Data | Kind::Text) {
                let field = slot.index() as u16;
                let text = matches!(slot.kind(), Kind::Text);
                if slot.repeats() {
                    if let [_, size @ 0..=127, value @ ..] = bytes {
                        if usize::from(*size) == value.len() {
                            if text && simdutf8::basic::from_utf8(value).is_err() {
                                return None;
                            }
                            wire.keep_run(field, |run| {
                                super::ByteRun::fixed(bytes, 2, bytes.len(), 1).settle(run);
                                Some(true)
                            })?;
                            return Some(());
                        }
                    }
                    let whole = wire.keep_run(field, |run| {
                        let mut end = 1;
                        let (ok, any) = super::decode::strings::parse_byte_run(
                            number, bytes, &mut end, text, run,
                        );
                        ok.ok()?;
                        if end < bytes.len() {
                            return Some(false);
                        }
                        (any && run.canonical(number).is_some()).then_some(true)
                    })?;
                    if whole {
                        return Some(());
                    }
                    // Other fields follow this list.
                } else if let Some((value, [])) = length(&bytes[1..]) {
                    if slot.implicit() && value.is_empty() {
                        return None;
                    }
                    if text && simdutf8::basic::from_utf8(value).is_err() {
                        return None;
                    }
                    wire.keep_bytes(bytes, field, bytes.len() - value.len());
                    return Some(());
                }
            }
        }
    }
    message(table, bytes, 0, crate::RECURSION_LIMIT - 1)?;
    wire.keep_bytes(bytes, u16::MAX, 0);
    Some(())
}

#[inline(always)]
pub(super) fn length(input: &[u8]) -> Option<(&[u8], &[u8])> {
    if let Some((&len @ 0..=127, rest)) = input.split_first() {
        return rest.split_at_checked(usize::from(len));
    }
    let mut pos = 0;
    let payload = read_len_bytes(input, &mut pos).ok()?;
    let n = pos - payload.len();
    if n > 1 && input[n - 1] == 0 {
        return None;
    }
    Some((payload, &input[pos..]))
}

#[inline(always)]
fn tag(input: &[u8]) -> Option<(u32, u32, &[u8])> {
    let first = *input.first()?;
    let wire = u32::from(first & 7);
    let low = u32::from((first >> 3) & 15);
    if first < 128 {
        return Some((low, wire, &input[1..]));
    }
    let second = *input.get(1)?;
    if second == 0 {
        return None;
    }
    if second < 128 {
        return Some((low + (u32::from(second) << 4), wire, &input[2..]));
    }
    let mut pos = 0;
    let (number, wire) = decode_tag(input, &mut pos).ok()?;
    if input[pos - 1] == 0 {
        return None;
    }
    Some((number, wire, &input[pos..]))
}

// The first low continuation bit gives the width without assembling a value.
#[inline(always)]
fn integer(input: &[u8], kind: Kind) -> Option<usize> {
    if matches!(kind, Kind::Bool) {
        return (*input.first()? <= 1).then_some(1);
    }
    if *input.first()? < 128 {
        return Some(1);
    }
    let index = if let Some(word) = input.first_chunk::<8>() {
        let end = (!u64::from_le_bytes(*word)) & 0x8080_8080_8080_8080;
        if end != 0 {
            end.trailing_zeros() as usize / 8
        } else if *input.get(8)? < 128 {
            8
        } else {
            9
        }
    } else {
        input.iter().position(|&b| b < 128)?
    };
    let last = *input.get(index)?;
    if last == 0 || (index == 9 && last != 1) {
        return None;
    }
    let fits = match kind {
        Kind::I32 => {
            index < 4
                || (index == 4 && last < 8)
                || (index == 9 && input[4] >= 0xf8 && input[5..9] == [255; 4])
        }
        Kind::U32 => index < 4 || (index == 4 && last < 16),
        _ => true,
    };
    fits.then_some(index + 1)
}

/// [`packed`] and [`maps`] for the slot builder. They are separate so that
/// verification alone keeps its inlined copies.
#[inline(never)]
pub(super) fn check_packed(f: &MiniField, bytes: &[u8]) -> Option<()> {
    packed(f, bytes)
}

#[inline(never)]
pub(super) fn check_maps(table: &MiniTable, number: u32, input: &[u8], budget: u32) -> Option<()> {
    maps(table, number, input, budget).map(|_| ())
}

#[inline(always)]
fn packed(f: &MiniField, mut bytes: &[u8]) -> Option<()> {
    use FieldType::*;
    if bytes.is_empty() {
        return None;
    }
    match f.ty {
        Float | Fixed32 | SFixed32 => (bytes.len() % 4 == 0).then_some(()),
        Double | Fixed64 | SFixed64 => (bytes.len() % 8 == 0).then_some(()),
        _ => {
            let kind = match f.ty {
                Bool => Kind::Bool,
                Int32 | Enum => Kind::I32,
                UInt32 | SInt32 => Kind::U32,
                UInt64 | Int64 | SInt64 => Kind::Wide,
                _ => return None,
            };
            while !bytes.is_empty() {
                bytes = &bytes[integer(bytes, kind)?..];
            }
            Some(())
        }
    }
}

// A strictly monotone set of canonical string keys has no duplicates.
// The normal map reader retains the last value for a non-unique key.
#[inline(always)]
fn maps<'a>(table: &MiniTable, number: u32, mut input: &'a [u8], budget: u32) -> Option<&'a [u8]> {
    use std::cmp::Ordering;
    if !table.is_map
        || !matches!(table.fields.first(), Some(f) if f.number == 1 && f.ty == FieldType::String)
    {
        return None;
    }
    let mut last: Option<&[u8]> = None;
    let mut order = Ordering::Equal;
    loop {
        let (value, rest) = length(input)?;
        // Exactly one key and value, both explicitly encoded in order.
        let (key, after) = length(value.strip_prefix(&[10])?)?;
        if after.is_empty() {
            return None;
        }
        if let Some(prev) = last {
            let direction = prev.cmp(key);
            if direction == Ordering::Equal || (order != Ordering::Equal && order != direction) {
                return None;
            }
            order = direction;
        }
        last = Some(key);
        message(table, value, 0, budget)?;
        if rest.is_empty() {
            return Some(rest);
        }
        let (next, wire, body) = tag(rest)?;
        if next != number {
            return Some(rest);
        }
        if wire != WIRE_LEN {
            return None;
        }
        input = body;
    }
}

pub(super) fn message<'a>(
    table: &MiniTable,
    mut buf: &'a [u8],
    group: u32,
    budget: u32,
) -> Option<&'a [u8]> {
    let mut minimum = 1;
    let mut required = table.required_count()?;
    while !buf.is_empty() {
        let (num, wire, input) = tag(buf)?;
        if wire == WIRE_EGROUP {
            return (num == group && num != 0 && required == 0).then_some(input);
        }
        if num < minimum {
            return None;
        }
        let slot = table.check(num, wire)?;
        minimum = num + u32::from(!slot.repeats());
        required = required.checked_sub(slot.required_unit())?;
        buf = match slot.kind() {
            Kind::Bool | Kind::I32 | Kind::U32 | Kind::Wide => {
                let n = integer(input, slot.kind())?;
                if slot.implicit() && input[0] == 0 {
                    return None;
                }
                &input[n..]
            }
            Kind::Fixed32 => {
                let (value, rest) = input.split_first_chunk::<4>()?;
                if slot.implicit() && *value == [0; 4] {
                    return None;
                }
                rest
            }
            Kind::Fixed64 => {
                let (value, rest) = input.split_first_chunk::<8>()?;
                if slot.implicit() && *value == [0; 8] {
                    return None;
                }
                rest
            }
            Kind::Data | Kind::Text => {
                let (value, rest) = length(input)?;
                if slot.implicit() && value.is_empty() {
                    return None;
                }
                if matches!(slot.kind(), Kind::Text)
                    && !value.is_ascii()
                    && simdutf8::basic::from_utf8(value).is_err()
                {
                    return None;
                }
                rest
            }
            Kind::Packed => {
                let (value, rest) = length(input)?;
                packed(&table.fields[slot.index()], value)?;
                rest
            }
            Kind::Child | Kind::Group => {
                let f = &table.fields[slot.index()];
                // SAFETY: generated links are immutable and live as long as the root.
                let sub = unsafe { f.sub.0.as_ref() }?;
                let child = budget.checked_sub(1)?;
                if f.is_map {
                    maps(sub, num, input, child)?
                } else if matches!(slot.kind(), Kind::Group) {
                    message(sub, input, num, child)?
                } else {
                    let (value, rest) = length(input)?;
                    message(sub, value, 0, child)?;
                    rest
                }
            }
            Kind::Invalid => return None,
        };
    }
    (group == 0 && required == 0).then_some(buf)
}

// Stop after a short prefix to bound the cost of successive getters. The
// persistent representation takes over for later fields or a group.
pub(super) fn lookup(table: MiniTablePtr, index: u32, buf: &[u8]) -> Option<Option<&[u8]>> {
    find(table, index, buf, 8)
}

/// As above, for a child. Walking further costs less than building slots.
pub(super) fn lookup_child(table: MiniTablePtr, index: u32, buf: &[u8]) -> Option<Option<&[u8]>> {
    find(table, index, buf, 32)
}

fn find(table: MiniTablePtr, index: u32, buf: &[u8], limit: usize) -> Option<Option<&[u8]>> {
    // SAFETY: only an owner with a validated frame calls this routine.
    let table = unsafe { table.0.as_ref() }?;
    let wanted = table.fields.get(index as usize)?.number;
    let mut rest = buf;
    for _ in 0..limit {
        if rest.is_empty() {
            return Some(None);
        }
        let (number, wire, value) = tag(rest)?;
        if number > wanted {
            return Some(None);
        }
        if number == wanted {
            return Some(Some(value));
        }
        if wire == crate::wire::WIRE_SGROUP {
            return None;
        }
        rest = skip(value, wire)?;
    }
    None
}

/// The rest of a verified frame after one tag.
#[inline(always)]
pub(super) fn next(input: &[u8]) -> Option<(u32, u32, &[u8])> {
    tag(input)
}

/// The rest of a verified frame after the value that follows a tag. Groups
/// are balanced and their depth was checked.
#[inline]
pub(super) fn skip(input: &[u8], wire: u32) -> Option<&[u8]> {
    match wire {
        crate::wire::WIRE_SGROUP => skip_group(input),
        _ => skip_value(input, wire),
    }
}

#[inline(always)]
fn skip_value(input: &[u8], wire: u32) -> Option<&[u8]> {
    use crate::wire::{WIRE_I32, WIRE_I64, WIRE_VARINT};
    match wire {
        WIRE_VARINT => input.get(integer(input, Kind::Wide)?..),
        WIRE_LEN => Some(length(input)?.1),
        WIRE_I32 => input.get(4..),
        WIRE_I64 => input.get(8..),
        _ => None,
    }
}

fn skip_group(mut rest: &[u8]) -> Option<&[u8]> {
    let mut depth = 1u32;
    loop {
        let (_, wire, value) = tag(rest)?;
        rest = match wire {
            crate::wire::WIRE_SGROUP => {
                depth += 1;
                value
            }
            WIRE_EGROUP => {
                depth -= 1;
                if depth == 0 {
                    return Some(value);
                }
                value
            }
            _ => skip_value(value, wire)?,
        };
    }
}
