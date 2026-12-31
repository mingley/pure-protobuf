//! Edit a verified frame without building its tree.
//!
//! The first exclusive access to a parsed message usually changes a few
//! fields and serializes the result. Such a message keeps its frame and a
//! short list of replaced fields. Encoding copies the frame around them.
//!
//! A child or collection opened for edits is built on its own and joins the
//! list. Its own children stay deferred as parts of the same frame. The whole tree is built once a reader needs a child or collection
//! of the frame, an edit sets a oneof or the list is full. An accessor that holds the
//! message's arena builds it in place. Others, including shared readers,
//! publish a separate tree through `OnceLock`. From then on that tree is
//! authoritative, and every access through [`resolve`] goes to its root.

use super::{
    Arena, EMPTY_BYTES, FieldKind, FieldSlots, MessagePtr, MiniField, MiniTable, MiniTablePtr,
    MsgData, StringOwners, StringValue, clone_field_kind, retains_frame,
};
use crate::error::{ParseError, SerializeError};
use crate::runtime::encode::ROOT_BUDGET;
use crate::runtime::{FieldType, canonical, decode};
use crate::wire::{decode_tag, read_len_bytes, skip_field_with_number_and_depth};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

// Every access searches the list, so keep it short.
const MAX_EDITS: usize = 8;
// A few fields are cheaper to build with their parent than on their own.
const EAGER_CHILD: usize = 32;

/// The new value of one field. `Slot(Empty)` clears it.
#[derive(Clone, Debug)]
pub(in crate::runtime) enum Edit {
    Slot(FieldKind),
    Long(Arc<[u8]>),
}

impl From<Edit> for StringValue {
    fn from(edit: Edit) -> Self {
        match edit {
            Edit::Slot(value) => Self::from(value.string_bytes().unwrap_or_default()),
            Edit::Long(bytes) => Self::Long(bytes),
        }
    }
}

impl From<StringValue> for Edit {
    fn from(value: StringValue) -> Self {
        match value {
            StringValue::Short(bytes) if bytes.len == 0 => {
                Self::Slot(FieldKind::Bytes(&EMPTY_BYTES))
            }
            StringValue::Short(bytes) => Self::Slot(FieldKind::Inline(bytes)),
            StringValue::Long(bytes) => Self::Long(bytes),
        }
    }
}

#[derive(Debug)]
pub struct Deferred {
    table: MiniTablePtr,
    // The verified input and the part of it that belongs to this message.
    frame: Arc<[u8]>,
    start: u32,
    end: u32,
    // How many levels of children verification allowed.
    budget: u32,
    edits: Vec<(u32, Edit)>,
    tree: OnceLock<(MessagePtr<()>, Arena)>,
}

impl Deferred {
    /// The whole frame must have been verified with this table. Verified
    /// frames have at most `u32::MAX` bytes.
    pub(super) fn new(table: MiniTablePtr, frame: Arc<[u8]>) -> Self {
        let end = frame.len();
        Self::part(table, frame, 0..end, ROOT_BUDGET)
    }

    /// One message inside a frame that was verified around it.
    fn part(table: MiniTablePtr, frame: Arc<[u8]>, part: Range<usize>, budget: u32) -> Self {
        Self {
            table,
            frame,
            start: part.start as u32,
            end: part.end as u32,
            budget,
            edits: Vec::new(),
            tree: OnceLock::new(),
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.tree.get().is_none()
    }

    fn wire(&self) -> &[u8] {
        &self.frame[self.start as usize..self.end as usize]
    }

    /// The message's bytes, if they still describe all of it.
    pub(super) fn unedited(&self) -> Option<(MiniTablePtr, &[u8])> {
        (self.edits.is_empty() && self.is_open()).then(|| (self.table, self.wire()))
    }

    /// As above, for a message that occupies its whole frame.
    pub(super) fn whole_frame(&self) -> Option<&Arc<[u8]>> {
        let (_, wire) = self.unedited()?;
        (wire.len() == self.frame.len()).then_some(&self.frame)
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
        let (_, edit) = self.edits.iter().find(|(i, _)| *i == index)?;
        Some(edit)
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

    /// Record an edit, or return it if it has to go to the tree.
    pub(super) fn record(&mut self, index: u32, mut edit: Edit) -> Result<(), Edit> {
        if !self.is_open() {
            return Err(edit);
        }
        let Some(field) = self.field(index).filter(|f| f.oneof_group == 0) else {
            return Err(edit);
        };
        if let Edit::Slot(value) = &mut edit {
            *value = value.singular(field);
        }
        if let Some((_, old)) = self.edits.iter_mut().find(|(i, _)| *i == index) {
            *old = edit;
        } else if self.edits.len() < MAX_EDITS {
            self.edits.push((index, edit));
        } else {
            return Err(edit);
        }
        Ok(())
    }

    /// Record the current value of one child or collection, so that it can
    /// be edited while the rest of the frame stays as it is. Its records
    /// are contiguous. Return `None` if the message needs its tree instead.
    fn open_field(&mut self, index: u32, arena: &Arena) -> Option<()> {
        if self.edit(index).is_some() {
            return Some(());
        }
        let field = self.field(index).filter(|f| f.oneof_group == 0)?;
        if self.edits.len() == MAX_EDITS {
            return None;
        }
        let records = self.records(0, field.number).ok()?;
        let value = if records.is_empty() {
            FieldKind::Empty
        } else {
            self.build_field(index, records, arena)?
        };
        self.edits.push((index, Edit::Slot(value)));
        Some(())
    }

    fn build_field(&self, index: u32, records: Range<usize>, arena: &Arena) -> Option<FieldKind> {
        let field = self.field(index)?;
        let start = self.start as usize;
        if field.is_map || !matches!(field.ty, FieldType::Message | FieldType::Group) {
            let records = start + records.start..start + records.end;
            return decode::materialize_field(
                self.table,
                index as usize,
                &self.frame,
                records,
                arena,
            );
        }
        // Each child is a part of the same frame and can stay deferred.
        let wire = self.wire();
        let budget = self.budget.checked_sub(1)?;
        let mut children = Vec::new();
        let mut pos = records.start;
        while pos < records.end {
            let tag = pos;
            let (number, kind) = decode_tag(wire, &mut pos).ok()?;
            let width = pos - tag;
            let body = if field.ty == FieldType::Group {
                let body = pos;
                skip_field_with_number_and_depth(wire, &mut pos, number, kind, 0).ok()?;
                // The end tag has the same width as this canonical one.
                body..pos.checked_sub(width)?
            } else {
                let len = read_len_bytes(wire, &mut pos).ok()?.len();
                pos - len..pos
            };
            let child = arena.alloc_msg(field.sub);
            let part = start + body.start..start + body.end;
            if part.len() <= EAGER_CHILD {
                decode::materialize(child, &self.frame, part, arena).ok()?;
            } else {
                let part = Self::part(field.sub, Arc::clone(&self.frame), part, budget);
                // SAFETY: this fresh message has no other user.
                unsafe { (*child).slots = FieldSlots::Deferred(part) };
            }
            if !field.repeated {
                return Some(FieldKind::Msg(child));
            }
            children.push(FieldKind::Msg(child));
        }
        Some(FieldKind::Repeated(arena.alloc_array_with_items(children)))
    }

    /// Where the records of a field are, or belong if there are none.
    /// `start` must be the position of an earlier record.
    fn records(&self, start: usize, number: u32) -> Result<Range<usize>, ParseError> {
        let wire = self.wire();
        let mut pos = start;
        let mut first = None;
        while pos < wire.len() {
            // Verification checked every tag and length and their order.
            let mut next = pos;
            let (found, kind) = decode_tag(wire, &mut next)?;
            if found > number {
                break;
            }
            if found == number {
                first.get_or_insert(pos);
            }
            skip_field_with_number_and_depth(wire, &mut next, found, kind, 0)?;
            pos = next;
        }
        Ok(first.unwrap_or(pos)..pos)
    }

    fn tree(&self) -> &(MessagePtr<()>, Arena) {
        self.tree.get_or_init(|| {
            let (arena, raw) = Arena::with_message(self.table);
            let root = MessagePtr {
                raw,
                _phantom: std::marker::PhantomData,
            };
            self.build(root, &arena);
            (root, arena)
        })
    }

    pub(super) fn tree_root(&self) -> &MsgData {
        // SAFETY: the published root is pinned in an arena that this value
        // owns. A shared borrow of the message covers its tree.
        unsafe { &*self.tree().0.raw }
    }

    pub(super) fn tree_root_mut(&mut self) -> &mut MsgData {
        // SAFETY: as above, for an exclusive borrow.
        unsafe { &mut *self.tree().0.raw }
    }

    // The fresh message must have the frame's table and belong to `arena`.
    fn build(&self, to: MessagePtr<()>, arena: &Arena) {
        #[allow(clippy::expect_used, reason = "the frame was verified for this table")]
        decode::materialize(
            to.raw,
            &self.frame,
            self.start as usize..self.end as usize,
            arena,
        )
        .expect("verified message");
        for (index, edit) in &self.edits {
            let value = match edit {
                Edit::Slot(value) => *value,
                Edit::Long(bytes) => to.local_mut().strs.insert(*index, Arc::clone(bytes)),
            };
            to.set_slot(*index, value);
        }
    }

    /// Copy an open message. Children of the edits are copied to `arena`.
    pub(super) fn copy(&self, arena: &Arena) -> Self {
        let wire = self.wire();
        let mut copy = if retains_frame(self.frame.len(), wire.len()) {
            let part = self.start as usize..self.end as usize;
            Self::part(self.table, Arc::clone(&self.frame), part, self.budget)
        } else {
            Self::part(self.table, wire.into(), 0..wire.len(), self.budget)
        };
        copy.edits.clone_from(&self.edits);
        for (_, edit) in &mut copy.edits {
            if let Edit::Slot(value) = edit {
                *value = clone_field_kind(*value, arena);
            }
        }
        copy
    }

    /// Room for the frame, the edits and their tags.
    pub(in crate::runtime) fn len_hint(&self) -> usize {
        let edits = self.edits.iter().map(|(_, edit)| match edit {
            Edit::Slot(_) => 16,
            Edit::Long(bytes) => bytes.len() + 8,
        });
        self.wire().len() + edits.sum::<usize>()
    }

    /// Visit the parts of an open message in field order: spans of the
    /// frame, and edits in place of the records of their fields.
    pub(in crate::runtime) fn parts<S>(
        &self,
        state: &mut S,
        mut copy: impl FnMut(&mut S, &[u8]),
        mut put: impl FnMut(&mut S, &MiniField, &Edit) -> Result<(), SerializeError>,
    ) -> Result<(), SerializeError> {
        let mut order = [(0, 0); MAX_EDITS];
        let mut count = 0;
        for (i, (index, _)) in self.edits.iter().enumerate() {
            let number = self.field(*index).map_or(0, |f| f.number);
            order[i] = (number, i);
            count += 1;
        }
        let order = &mut order[..count];
        order.sort_unstable();
        let wire = self.wire();
        let mut start = 0;
        for &(number, i) in &*order {
            let records = self
                .records(start, number)
                .map_err(|_| SerializeError::new("invalid verified frame"))?;
            copy(state, &wire[start..records.start]);
            start = records.end;
            let (index, edit) = &self.edits[i];
            if let Some(field) = self.field(*index) {
                put(state, field, edit)?;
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
        FieldSlots::Deferred(value) => value.tree().0.raw,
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
        let data = self.local_mut();
        // SAFETY: the linked table outlives its messages.
        let fields = unsafe { data.mt.0.as_ref() }.map_or(0, |t| t.fields.len());
        let slots = std::mem::replace(&mut data.slots, FieldSlots::new(fields));
        data.strs = StringOwners::Empty;
        if let FieldSlots::Deferred(frame) = slots {
            let to = MessagePtr {
                raw: self.raw,
                _phantom: std::marker::PhantomData,
            };
            frame.build(to, arena);
        }
    }
}

#[cfg(test)]
mod tests;
