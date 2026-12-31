//! Edit a verified frame without building its tree.
//!
//! The first exclusive access to a parsed message usually changes a few
//! fields and serializes the result. Such a message keeps its frame and a
//! short list of replaced fields. Encoding copies the frame around them.
//!
//! A child or collection opened for edits is built on its own and joins the
//! list. The slots of the message are built once a reader needs a child or
//! collection of the frame, an edit sets a oneof or the list is full. Either
//! way, larger children stay deferred as parts of the same frame.
//!
//! An accessor that holds the message's arena builds the slots in place.
//! Others, including shared readers, publish a separate root through
//! [`Root`]. From then on that root is authoritative, and every access
//! through [`resolve`] goes to it.

use super::{
    Arena, DENSE_FIELDS, FieldKind, FieldSlots, MessagePtr, MiniField, MiniTable, MiniTablePtr,
    MsgData, Root, StringOwners, clone_field_kind, retains_frame,
};
use crate::error::SerializeError;
use crate::runtime::encode::ROOT_BUDGET;
use crate::runtime::list::Slots;
use crate::runtime::{
    FieldType,
    canonical::{self, Frame, Wire},
    decode,
    short::Short,
    usage,
};
use crate::wire::read_len_bytes;
use std::ops::Range;
use std::sync::Arc;

// Every access searches the list, so keep it short.
const MAX_EDITS: usize = 8;
// From this many on, slots would have been cheaper. Count it once.
const SEVERAL: usize = 4;
// A few fields are cheaper to build with their parent than on their own.
pub(in crate::runtime) const EAGER_CHILD: usize = 32;

impl Edit {
    /// Replace a value that owns nothing.
    #[inline(always)]
    pub(super) fn fill(&mut self, value: Self) {
        debug_assert!(matches!(self, Self::Slot(_)));
        std::mem::forget(std::mem::replace(self, value));
    }
}

/// The new value of one field of the frame.
#[derive(Clone, Debug)]
struct Item {
    index: u32,
    /// Where the field's records start in the message, or would, if an
    /// earlier access had to find out. Otherwise `UNKNOWN`.
    at: u32,
    edit: Edit,
}

/// No record starts here, because frames have at most `u32::MAX` bytes.
const UNKNOWN: u32 = u32::MAX;

/// Most messages get one edit, which needs no allocation.
#[derive(Clone, Debug, Default)]
enum Edits {
    #[default]
    None,
    One(Item),
    More(Vec<Item>),
}

#[allow(
    clippy::expect_used,
    clippy::unreachable,
    reason = "the edit was just added"
)]
impl Edits {
    #[inline(always)]
    fn as_slice(&self) -> &[Item] {
        match self {
            Self::None => &[],
            Self::One(edit) => std::slice::from_ref(edit),
            Self::More(edits) => edits,
        }
    }

    #[inline(always)]
    fn as_mut_slice(&mut self) -> &mut [Item] {
        match self {
            Self::None => &mut [],
            Self::One(edit) => std::slice::from_mut(edit),
            Self::More(edits) => edits,
        }
    }

    /// Add an edit that clears the field, for the caller to replace.
    #[inline]
    fn push(&mut self, index: u32, at: u32, table: MiniTablePtr) -> &mut Edit {
        let edit = Edit::Slot(FieldKind::Empty);
        let item = Item { index, at, edit };
        if matches!(self, Self::None) {
            *self = Self::One(item);
        } else {
            if let Self::One(_) = self {
                let mut edits = Vec::with_capacity(4);
                if let Self::One(first) = std::mem::take(self) {
                    edits.push(first);
                }
                *self = Self::More(edits);
            }
            if let Self::More(edits) = self {
                edits.push(item);
                if edits.len() == SEVERAL {
                    usage::needed_slots(table);
                }
            }
        }
        match self {
            Self::One(item) => &mut item.edit,
            Self::More(edits) => &mut edits.last_mut().expect("just added").edit,
            Self::None => unreachable!("just added"),
        }
    }
}

/// The new value of one field. `Slot(Empty)` clears it.
#[derive(Clone, Debug)]
pub(in crate::runtime) enum Edit {
    Slot(FieldKind),
    Long(Arc<[u8]>),
}

fn shared(buf: Arc<[u8]>) -> Frame {
    Frame::Shared {
        field: u16::MAX,
        start: 0,
        buf,
    }
}

#[derive(Debug)]
pub struct Deferred {
    table: MiniTablePtr,
    // The verified input and the part of it that belongs to this message.
    frame: Wire,
    start: u32,
    end: u32,
    // How many levels of children verification allowed.
    budget: u32,
    edits: Edits,
    tree: Root,
    // A message with nothing but the first child or collection of the frame
    // that a reader asked for. The frame does not change, so neither does
    // this. Edits and the tree come first.
    first: Root,
}

impl Deferred {
    /// The whole frame must have been verified with this table. Verified
    /// frames have at most `u32::MAX` bytes.
    #[inline]
    pub(super) fn new(table: MiniTablePtr, frame: Arc<[u8]>) -> Self {
        let end = frame.len();
        Self::over(table, shared(frame), 0..end, ROOT_BUDGET)
    }

    /// As above, for a short frame.
    #[inline(always)]
    pub(super) fn short(table: MiniTablePtr, frame: &Short) -> Self {
        let source = Frame::Inline(frame.clone());
        Self::over(table, source, 0..frame.len(), ROOT_BUDGET)
    }

    /// One message inside a frame that was verified around it.
    #[inline]
    pub(in crate::runtime) fn part(
        table: MiniTablePtr,
        frame: &Arc<[u8]>,
        part: Range<usize>,
        budget: u32,
    ) -> Self {
        Self::over(table, shared(Arc::clone(frame)), part, budget)
    }

    #[inline(always)]
    fn over(table: MiniTablePtr, frame: Frame, part: Range<usize>, budget: u32) -> Self {
        Self {
            table,
            frame: Wire::new(Some(frame)),
            start: part.start as u32,
            end: part.end as u32,
            budget,
            edits: Edits::None,
            tree: Root::default(),
            first: Root::default(),
        }
    }

    #[inline(always)]
    pub(super) fn is_open(&self) -> bool {
        !self.tree.is_set()
    }

    #[inline(always)]
    fn source(&self) -> &[u8] {
        match self.frame.as_ref() {
            Some(frame) => frame.bytes(),
            None => &[],
        }
    }

    fn shared(&self) -> Option<&Arc<[u8]>> {
        self.frame.as_ref()?.shared()
    }

    #[inline(always)]
    fn wire(&self) -> &[u8] {
        &self.source()[self.start as usize..self.end as usize]
    }

    /// Whether the frame is short and has only singular scalars and strings.
    fn is_flat(&self) -> bool {
        // SAFETY: the linked table outlives its messages.
        let table: Option<&MiniTable> = unsafe { self.table.0.as_ref() };
        let mut rest = self.wire();
        if rest.len() > EAGER_CHILD {
            return false;
        }
        while !rest.is_empty() {
            let after = canonical::next(rest).and_then(|(number, wire, value)| {
                let slot = table?.check(number, wire)?;
                (!slot.repeats() && slot.is_plain()).then_some(())?;
                canonical::skip(value, wire)
            });
            match after {
                Some(after) => rest = after,
                None => return false,
            }
        }
        true
    }

    // Slots for a few fields cost less than a long list of edits.
    #[inline(always)]
    fn max_edits(&self) -> usize {
        // SAFETY: the linked table outlives its messages.
        let fields = unsafe { self.table.0.as_ref() }.map_or(0, |t| t.fields.len());
        if fields > MAX_EDITS && self.end - self.start <= EAGER_CHILD as u32 {
            3
        } else {
            MAX_EDITS
        }
    }

    /// The message's bytes, if they still describe all of it.
    pub(super) fn unedited(&self) -> Option<(MiniTablePtr, &[u8])> {
        (matches!(self.edits, Edits::None) && self.is_open()).then(|| (self.table, self.wire()))
    }

    /// As above, for a message that occupies its whole frame.
    #[inline(always)]
    pub(super) fn whole_frame(&self) -> Option<&Frame> {
        let (_, wire) = self.unedited()?;
        (wire.len() == self.source().len()).then_some(self.frame.as_ref()?)
    }

    /// Whether this message can be encoded from its frame with this many
    /// levels left. Otherwise it may be too deep, and the tree finds out.
    pub(in crate::runtime) fn fits(&self, remaining: u32) -> bool {
        remaining >= self.budget
    }

    /// Whether two unedited messages have the same frame.
    pub(in crate::runtime) fn same_frame(&self, other: &Self) -> bool {
        let (Some((a, x)), Some((b, y))) = (self.unedited(), other.unedited()) else {
            return false;
        };
        a.0 == b.0 && x == y
    }

    fn field(&self, index: u32) -> Option<&MiniField> {
        // SAFETY: the linked table outlives its messages.
        let table: &MiniTable = unsafe { self.table.0.as_ref() }?;
        table.fields.get(index as usize)
    }

    fn edit(&self, index: u32) -> Option<&Edit> {
        let mut edits = self.edits.as_slice().iter();
        Some(&edits.find(|item| item.index == index)?.edit)
    }

    /// The value of a field, if it is known without the tree. Strings are
    /// left to [`Self::bytes`].
    pub(super) fn peek(&self, index: u32) -> Option<FieldKind> {
        if !self.is_open() {
            return None;
        }
        match self.edit(index) {
            Some(Edit::Slot(value)) => return Some(*value),
            Some(Edit::Long(_)) => return None,
            None => {}
        }
        let Some(value) = canonical::lookup(self.table, index, self.wire())? else {
            return Some(FieldKind::Empty);
        };
        let field = self.field(index)?;
        if field.repeated || field.is_map {
            return None;
        }
        // Anything but a scalar is an error here.
        decode::decode_scalar(field.ty, value, &mut 0).ok()
    }

    /// A child or collection of the frame for a reader. The first one that is
    /// asked for is built on its own, and any other builds the tree.
    #[inline(never)]
    pub(super) fn first(&self, index: u32) -> Option<FieldKind> {
        if !self.is_open() || self.edit(index).is_some() {
            return None;
        }
        if self.first.is_set() {
            return self.first_value(index);
        }
        let field = self.field(index)?;
        let scalar = !matches!(field.ty, FieldType::Message | FieldType::Group);
        if scalar && !field.repeated && !field.is_map {
            return None;
        }
        let (at, found) = self.seek(0, field.number)?;
        if !found {
            return None;
        }
        self.publish_first(index, |arena| self.build_field(index, at, arena))
    }

    /// As above, for the bytes that [`Self::child`] found.
    #[inline(never)]
    pub(super) fn first_child(&self, index: u32, bytes: &[u8]) -> Option<*mut MsgData> {
        if !self.is_open() || self.edit(index).is_some() {
            return None;
        }
        let value = if self.first.is_set() {
            self.first_value(index)
        } else {
            let source = self.source();
            let start = bytes.as_ptr().addr().checked_sub(source.as_ptr().addr())?;
            let part = start..start + bytes.len();
            let field = self.field(index)?;
            self.publish_first(index, |arena| {
                Some(FieldKind::Msg(self.build_child(field.sub, part, arena)?))
            })
        };
        match value? {
            FieldKind::Msg(child) => Some(child),
            _ => None,
        }
    }

    fn first_value(&self, index: u32) -> Option<FieldKind> {
        let (raw, _) = self.first.get()?;
        // SAFETY: the published message is pinned in an arena that this
        // value owns, and nobody changes it.
        let value = unsafe { &*raw }.slots.get(index as usize).copied();
        value.filter(FieldKind::is_present)
    }

    fn publish_first(
        &self,
        index: u32,
        build: impl FnOnce(&Arena) -> Option<FieldKind>,
    ) -> Option<FieldKind> {
        // SAFETY: this writes all of the slots.
        let (arena, raw) = unsafe {
            let room = index as usize + 1;
            Arena::with_root(self.table, |to| to.write(FieldSlots::new(room)))
        };
        let value = build(&arena)?;
        MessagePtr::<()>::at(raw).set_slot(index, value);
        self.first.get_or_init(|| arena);
        self.first_value(index)
    }

    /// The bytes of a child that was not opened for edits. `None` leaves
    /// the field to the slots.
    pub(super) fn child(&self, index: u32) -> Option<Option<(MiniTablePtr, &[u8])>> {
        if !self.is_open() || self.edit(index).is_some() {
            return None;
        }
        let field = self.field(index)?;
        if field.repeated || field.is_map || field.ty != FieldType::Message {
            return None;
        }
        match canonical::lookup_child(self.table, index, self.wire())? {
            Some(value) => {
                let bytes = read_len_bytes(value, &mut 0).ok()?;
                Some(Some((field.sub, bytes)))
            }
            None => Some(None),
        }
    }

    pub(super) fn has(&self, index: u32) -> Option<bool> {
        if !self.is_open() {
            return None;
        }
        match self.edit(index) {
            Some(Edit::Slot(value)) => Some(value.is_present()),
            Some(Edit::Long(_)) => Some(true),
            None => Some(canonical::lookup(self.table, index, self.wire())?.is_some()),
        }
    }

    /// A singular string or bytes field, if it is known without the tree.
    pub(super) fn bytes(&self, index: u32) -> Option<Option<&[u8]>> {
        if !self.is_open() {
            return None;
        }
        match self.edit(index) {
            Some(Edit::Slot(value)) => return Some(value.string_bytes()),
            Some(Edit::Long(bytes)) => return Some(Some(bytes)),
            None => {}
        }
        let field = self.field(index)?;
        if field.repeated || !matches!(field.ty, FieldType::String | FieldType::Bytes) {
            return None;
        }
        match canonical::lookup(self.table, index, self.wire())? {
            Some(value) => read_len_bytes(value, &mut 0).ok().map(Some),
            None => Some(None),
        }
    }

    /// Clear a field and return the place for its new value, and whether a
    /// default value has to leave it clear. `None` leaves the edit to the
    /// slots. Fill in the value right there. See [`Short`] on why.
    #[inline]
    pub(super) fn entry(&mut self, index: u32) -> Option<(&mut Edit, bool)> {
        if !self.is_open() {
            return None;
        }
        let field = self.field(index).filter(|f| f.oneof_group == 0)?;
        let implicit = field.proto3_singular;
        let edits = self.edits.as_slice();
        let at = edits.iter().position(|item| item.index == index);
        let edit = match at {
            Some(at) => {
                let edit = &mut self.edits.as_mut_slice().get_mut(at)?.edit;
                *edit = Edit::Slot(FieldKind::Empty);
                edit
            }
            None if edits.len() < self.max_edits() => self.edits.push(index, UNKNOWN, self.table),
            None => return None,
        };
        Some((edit, implicit))
    }

    /// Record the current value of one child or collection, so that it can
    /// be edited while the rest of the frame stays as it is. Its records
    /// are contiguous. Return `None` if the message needs its tree instead.
    fn open_field(&mut self, index: u32, arena: &Arena) -> Option<()> {
        if self.edit(index).is_some() {
            return Some(());
        }
        let field = self.field(index).filter(|f| f.oneof_group == 0)?;
        if self.edits.as_slice().len() >= self.max_edits() {
            return None;
        }
        let (at, found) = self.seek(0, field.number)?;
        let value = if found {
            self.build_field(index, at, arena)?
        } else {
            FieldKind::Empty
        };
        let edit = self.edits.push(index, at as u32, self.table);
        edit.fill(Edit::Slot(value));
        Some(())
    }

    /// The child in a singular message field for an exclusive user, after
    /// creating it if necessary. `None` leaves this to the general path.
    pub(super) fn child_mut(
        &mut self,
        index: u32,
        table: MiniTablePtr,
        arena: &Arena,
    ) -> Option<*mut MsgData> {
        if !self.is_open() {
            return None;
        }
        let known = self.edits.as_slice();
        if let Some(place) = known.iter().position(|item| item.index == index) {
            return match &mut self.edits.as_mut_slice().get_mut(place)?.edit {
                Edit::Slot(FieldKind::Msg(child)) => Some(*child),
                edit @ Edit::Slot(FieldKind::Empty) => {
                    let child = arena.alloc_msg(table);
                    edit.fill(Edit::Slot(FieldKind::Msg(child)));
                    Some(child)
                }
                _ => None,
            };
        }
        let field = self.field(index).filter(|f| f.oneof_group == 0)?;
        if field.repeated || field.is_map || known.len() >= self.max_edits() {
            return None;
        }
        let (at, found) = self.seek(0, field.number)?;
        let child = if !found {
            arena.alloc_msg(table)
        } else if field.ty == FieldType::Message {
            let (_, _, value) = canonical::next(self.wire().get(at..)?)?;
            let bytes = read_len_bytes(value, &mut 0).ok()?;
            let source = self.source().as_ptr().addr();
            let start = bytes.as_ptr().addr().checked_sub(source)?;
            self.build_child(field.sub, start..start + bytes.len(), arena)?
        } else {
            match self.build_field(index, at, arena)? {
                FieldKind::Msg(child) => child,
                _ => return None,
            }
        };
        let edit = self.edits.push(index, at as u32, self.table);
        edit.fill(Edit::Slot(FieldKind::Msg(child)));
        Some(child)
    }

    /// The value of the field whose first record is at `at`.
    fn build_field(&self, index: u32, at: usize, arena: &Arena) -> Option<FieldKind> {
        let field = self.field(index)?;
        let start = self.start as usize;
        if field.is_map || !matches!(field.ty, FieldType::Message | FieldType::Group) {
            let end = self.run_end(at, field.number)?;
            return decode::materialize_field(
                self.table,
                index as usize,
                &self.source()[start + at..start + end],
                self.shared(),
                self.budget,
                arena,
            );
        }
        // Each child is a part of the same frame and can stay deferred.
        let wire = self.wire();
        let mut children = Slots::default();
        let mut rest = &wire[at..];
        while !rest.is_empty() {
            let (number, kind, value) = canonical::next(rest)?;
            if number != field.number {
                break;
            }
            let width = rest.len() - value.len();
            let after = canonical::skip(value, kind)?;
            let end = wire.len() - after.len();
            let body = if field.ty == FieldType::Group {
                // The end tag has the same width as this canonical one.
                wire.len() - value.len()..end.checked_sub(width)?
            } else {
                end - read_len_bytes(value, &mut 0).ok()?.len()..end
            };
            let part = start + body.start..start + body.end;
            let child = self.build_child(field.sub, part, arena)?;
            if !field.repeated {
                return Some(FieldKind::Msg(child));
            }
            if children.is_empty() {
                children = arena.list_slots();
            }
            children.push(FieldKind::Msg(child));
            rest = after;
        }
        Some(FieldKind::Repeated(arena.alloc_array_with_items(children)))
    }

    /// Build the child in this part of the source.
    fn build_child(
        &self,
        table: MiniTablePtr,
        part: Range<usize>,
        arena: &Arena,
    ) -> Option<*mut MsgData> {
        let budget = self.budget.checked_sub(1)?;
        if let Some(frame) = self.shared().filter(|_| part.len() > EAGER_CHILD) {
            usage::deferred(table);
            return Some(arena.alloc_deferred(table, || Self::part(table, frame, part, budget)));
        }
        let child = arena.alloc_msg(table);
        let bytes = self.source().get(part)?;
        decode::materialize(child, bytes, self.shared(), budget, arena).ok()?;
        Some(child)
    }

    /// Where the first record of a field is, or belongs if there is none.
    /// `start` must be the position of an earlier record.
    #[inline]
    fn seek(&self, start: usize, number: u32) -> Option<(usize, bool)> {
        let wire = self.wire();
        let mut rest = wire.get(start..)?;
        // Verification checked every tag and length and their order.
        while !rest.is_empty() {
            let (found, kind, value) = canonical::next(rest)?;
            if found >= number {
                return Some((wire.len() - rest.len(), found == number));
            }
            rest = canonical::skip(value, kind)?;
        }
        Some((wire.len(), false))
    }

    /// The end of the records of a field, which are contiguous.
    #[inline]
    fn run_end(&self, start: usize, number: u32) -> Option<usize> {
        let wire = self.wire();
        let mut rest = wire.get(start..)?;
        while !rest.is_empty() {
            let (found, kind, value) = canonical::next(rest)?;
            if found != number {
                break;
            }
            rest = canonical::skip(value, kind)?;
        }
        Some(wire.len() - rest.len())
    }

    /// The records of a field, or the empty place where they belong.
    #[inline]
    fn records(&self, start: usize, number: u32) -> Option<Range<usize>> {
        let wire = self.wire();
        let mut rest = wire.get(start..)?;
        let mut first = None;
        while !rest.is_empty() {
            let (found, kind, value) = canonical::next(rest)?;
            if found >= number {
                first.get_or_insert(rest.len());
                if found != number {
                    break;
                }
            }
            rest = canonical::skip(value, kind)?;
        }
        let end = wire.len() - rest.len();
        Some(first.map_or(end, |left| wire.len() - left)..end)
    }

    fn tree(&self) -> *mut MsgData {
        let build = || {
            let (arena, raw) = Arena::with_message(self.table);
            self.build(MessagePtr::at(raw), &arena);
            arena
        };
        self.tree.get_or_init(build).0
    }

    pub(super) fn tree_root(&self) -> &MsgData {
        // SAFETY: the published root is pinned in an arena that this value
        // owns. A shared borrow of the message covers its tree.
        unsafe { &*self.tree() }
    }

    pub(super) fn tree_root_mut(&mut self) -> &mut MsgData {
        // SAFETY: as above, for an exclusive borrow.
        unsafe { &mut *self.tree() }
    }

    // The fresh message must have the frame's table and belong to `arena`.
    fn build(&self, to: MessagePtr<()>, arena: &Arena) {
        if self.edits.as_slice().len() < SEVERAL {
            usage::needed_slots(self.table);
        }
        #[allow(clippy::expect_used, reason = "the frame was verified for this table")]
        decode::materialize(to.raw, self.wire(), self.shared(), self.budget, arena)
            .expect("verified message");
        for item in self.edits.as_slice() {
            let value = match &item.edit {
                Edit::Slot(value) => *value,
                Edit::Long(bytes) => to.local_mut().strs.insert(item.index, Arc::clone(bytes)),
            };
            to.set_slot(item.index, value);
        }
    }

    /// Copy an open message. Children of the edits are copied to `arena`.
    pub(super) fn copy(&self, arena: &Arena) -> Self {
        let wire = self.wire();
        let mut copy = match self.shared() {
            Some(frame) if wire.len() > 26 && retains_frame(frame.len(), wire.len()) => {
                let part = self.start as usize..self.end as usize;
                Self::part(self.table, frame, part, self.budget)
            }
            _ => Self::over(
                self.table,
                Frame::new(wire, u16::MAX, 0),
                0..wire.len(),
                self.budget,
            ),
        };
        if matches!(self.edits, Edits::None) {
            return copy;
        }
        copy.edits = self.edits.clone();
        for item in copy.edits.as_mut_slice() {
            if let Edit::Slot(value) = &mut item.edit {
                *value = clone_field_kind(*value, arena);
            }
        }
        copy
    }

    /// Room for the frame, the edits and their tags.
    pub(in crate::runtime) fn len_hint(&self) -> usize {
        let mut len = self.wire().len();
        for item in self.edits.as_slice() {
            len += match &item.edit {
                Edit::Slot(_) => 24,
                Edit::Long(bytes) => bytes.len() + 8,
            };
        }
        len
    }

    /// Visit the parts of an open message in field order: spans of the
    /// frame, and edits in place of the records of their fields.
    pub(in crate::runtime) fn parts<S>(
        &self,
        state: &mut S,
        mut copy: impl FnMut(&mut S, &[u8]),
        mut put: impl FnMut(&mut S, &MiniField, &Edit) -> Result<(), SerializeError>,
    ) -> Result<(), SerializeError> {
        let wire = self.wire();
        let mut start = 0;
        let mut step = |state: &mut S, item: &Item| {
            let field = self.field(item.index);
            let number = field.map_or(0, |f| f.number);
            // A known position is never before the previous field's records.
            let from = if item.at == UNKNOWN {
                start
            } else {
                item.at as usize
            };
            let records = self
                .records(from, number)
                .ok_or_else(|| SerializeError::new("invalid verified frame"))?;
            copy(state, &wire[start..records.start]);
            start = records.end;
            field.map_or(Ok(()), |field| put(state, field, &item.edit))
        };
        match &self.edits {
            Edits::None => {}
            Edits::One(item) => step(state, item)?,
            Edits::More(edits) => {
                let mut order = [(0, 0); MAX_EDITS];
                let order = &mut order[..edits.len()];
                for (i, item) in edits.iter().enumerate() {
                    order[i] = (self.field(item.index).map_or(0, |f| f.number), i);
                }
                order.sort_unstable();
                for &(_, i) in &*order {
                    step(state, &edits[i])?;
                }
            }
        }
        copy(state, &wire[start..]);
        Ok(())
    }
}

impl MsgData {
    /// The frame and edits of a message without a tree.
    #[inline(always)]
    pub(in crate::runtime) fn deferred(&self) -> Option<&Deferred> {
        match &self.slots {
            FieldSlots::Deferred(value) if value.is_open() => Some(value),
            _ => None,
        }
    }

    /// The message that holds the slots, after building them if necessary.
    #[inline(always)]
    pub(in crate::runtime) fn resolved(&self) -> &Self {
        match &self.slots {
            FieldSlots::Deferred(frame) => frame.tree_root(),
            _ => self,
        }
    }
}

/// The location of the slots, for an exclusive user of `raw`.
///
/// # Safety
/// `raw` must designate a live message.
#[inline(always)]
pub(in crate::runtime) unsafe fn resolve(raw: *mut MsgData) -> *mut MsgData {
    // SAFETY: guaranteed by the caller. The tree's root was allocated
    // through its own pointer, which this borrow does not restrict.
    match unsafe { &(*raw).slots } {
        FieldSlots::Deferred(value) => value.tree(),
        _ => raw,
    }
}

impl<T> MessagePtr<T> {
    /// Build an open message in place. Requires exclusive access and the
    /// arena that owns the message.
    #[inline]
    pub(in crate::runtime) fn settle(self, arena: &Arena) {
        if self.local_mut().deferred().is_some() {
            self.settle_frame(arena);
        }
    }

    /// Prepare one child or collection for edits. An open message usually
    /// stays open and builds only this field.
    #[inline]
    pub(super) fn settle_for(self, index: u32, arena: &Arena) {
        if let FieldSlots::Deferred(frame) = &mut self.local_mut().slots {
            if frame.is_open() && frame.open_field(index, arena).is_none() {
                self.settle_frame(arena);
            }
        }
    }

    #[inline(never)]
    fn settle_frame(self, arena: &Arena) {
        // SAFETY: the linked table outlives its messages.
        let fields = unsafe { self.local().mt.0.as_ref() }.map_or(0, |t| t.fields.len());
        let mut slots = FieldSlots::new(fields);
        if fields <= DENSE_FIELDS {
            // A setter has no arena to grow in.
            arena.reserve_slots(&mut slots, fields);
        }
        self.settle_into(slots, arena);
    }

    /// Build a small open message in place for an exclusive user without its
    /// arena. This works if nothing in the frame needs one. Others keep
    /// their separate tree.
    pub(super) fn settle_flat(self) {
        const MOST: usize = 64;
        let Some(frame) = self.local().deferred() else {
            return;
        };
        // SAFETY: the linked table outlives its messages.
        let fields = unsafe { frame.table.0.as_ref() }.map_or(usize::MAX, |t| t.fields.len());
        if fields > MOST || !frame.is_flat() {
            return;
        }
        let mut slots = FieldSlots::new(fields);
        if fields > slots.len() {
            // Room for every field, which the reader would take from its arena.
            slots.grow(fields - 1, fields);
        }
        let arena = Arena::new();
        self.settle_into(slots, &arena);
        assert!(arena.is_unused(), "a flat message has no children");
    }

    fn settle_into(self, slots: FieldSlots, arena: &Arena) {
        let data = self.local_mut();
        let slots = std::mem::replace(&mut data.slots, slots);
        data.strs = StringOwners::Empty;
        if let FieldSlots::Deferred(frame) = slots {
            frame.build(MessagePtr::at(self.raw), arena);
        }
    }
}

#[cfg(test)]
mod tests;
