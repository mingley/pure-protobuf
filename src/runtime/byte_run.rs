use super::FieldKind;
use super::slots::SharedSlots;
use std::ops::Range;
use std::sync::{Arc, OnceLock, RwLockReadGuard, RwLockWriteGuard};

// The decoder validates LEN and any required UTF-8 before copying exactly
// this field's run. Fixed records include their canonical wire headers.
// Variable records store only checked offsets into the copied span.
#[derive(Debug, Clone)]
pub(crate) struct ByteRun(Run);

#[derive(Debug, Clone)]
enum Run {
    Inline {
        wire: [u8; 20],
        len: u8,
        width: u8,
        prefix: u8,
    },
    Fixed {
        wire: Arc<[u8]>,
        count: u32,
        width: u16,
        prefix: u8,
    },
    // A real payload starts after its tag and LEN, even if empty.
    // A zero start marks an unused slot, leaving room for the flag.
    Short {
        wire: Arc<[u8]>,
        ranges: [Range<u8>; 3],
        canonical: bool,
    },
    // The same layout as a short run, inside a frame that its message
    // already holds. One pointer keeps every run at 24 bytes, because a
    // parsed message carries a run inline.
    Window {
        frame: SharedFrame,
        start: u32,
        ranges: [Range<u8>; 3],
    },
    Variable(Arc<Variable>),
}

/// A verified frame shared by all short runs of one message tree.
pub(super) type SharedFrame = Arc<Arc<[u8]>>;

const _: () = assert!(std::mem::size_of::<ByteRun>() == 24);

#[derive(Debug)]
struct Variable {
    field: Option<std::num::NonZeroU32>,
    wire: Vec<u8>,
    ranges: Vec<Range<u32>>,
}

impl ByteRun {
    pub(super) fn fixed(wire: &[u8], prefix: usize, width: usize, count: usize) -> Self {
        // One-byte tags plus at most two bytes of LEN keep width < 16 KiB + 3.
        debug_assert!(width <= u16::MAX as usize && prefix <= 3);
        debug_assert!(wire.len() <= u32::MAX as usize && wire.len() == count * width);
        if wire.len() <= 20 {
            let mut bytes = [0; 20];
            bytes[..wire.len()].copy_from_slice(wire);
            return Self(Run::Inline {
                wire: bytes,
                len: wire.len() as u8,
                width: width as u8,
                prefix: prefix as u8,
            });
        }
        Self(Run::Fixed {
            wire: Arc::from(wire),
            count: count as u32,
            width: width as u16,
            prefix: prefix as u8,
        })
    }

    // Interleaved fields often keep the same payload width. Reuse the
    // first validated header to canonicalize any padded tags or lengths.
    // The joined records cannot exceed their disjoint spans in the frame.
    pub(super) fn gather_fixed(&self, buf: &[u8], later: &[Range<u32>]) -> Option<Self> {
        let (first, width, prefix) = self.fixed_records()?;
        let payload = usize::from(width) - usize::from(prefix);
        if !later.iter().all(|span| span.len() == payload) {
            return None;
        }
        let count = self.len() + later.len();
        let size = count * usize::from(width);
        let mut wire = Arc::<[u8]>::from_iter(std::iter::repeat_n(0, size));
        let (head, tail) = Arc::get_mut(&mut wire)?.split_at_mut(first.len());
        head.copy_from_slice(first);
        // Fixed runs have a one-byte key and a one- or two-byte LEN.
        // Use constant-size stores for the header of each short record.
        let header = &first[..2];
        for (record, span) in tail.chunks_exact_mut(usize::from(width)).zip(later) {
            let (key, mut value) = record.split_at_mut(2);
            key.copy_from_slice(header);
            if prefix == 3 {
                value[0] = first[2];
                value = &mut value[1..];
            }
            value.copy_from_slice(&buf[span.start as usize..span.end as usize]);
        }
        Some(Self(Run::Fixed {
            wire,
            count: count as u32,
            width,
            prefix,
        }))
    }

    // Only validated spans from one u32-sized frame reach this constructor.
    // Pack exactly their payloads, without retaining intervening wire fields.
    pub(super) fn gathered<'a>(values: impl Iterator<Item = &'a [u8]> + Clone) -> Self {
        let len = values.clone().map(<[u8]>::len).sum::<usize>();
        debug_assert!(len <= u32::MAX as usize);
        // A non-zero capacity keeps owner() distinct even for empty payloads.
        let mut wire = Vec::with_capacity(len.max(1));
        let ranges = values
            .map(|value| {
                let start = wire.len() as u32;
                wire.extend_from_slice(value);
                start..wire.len() as u32
            })
            .collect();
        Self(Run::Variable(Arc::new(Variable {
            field: None,
            wire,
            ranges,
        })))
    }

    pub(super) fn short(
        wire: &[u8],
        ranges: [Range<u8>; 3],
        count: usize,
        canonical: bool,
    ) -> Self {
        let end = ranges[count - 1].end as usize;
        Self(Run::Short {
            wire: Arc::from(&wire[..end]),
            ranges,
            canonical,
        })
    }

    /// One to three canonical records inside a verified frame. The caller
    /// checks that this run may keep the whole frame.
    #[inline(always)]
    pub(super) fn window(wire: &[u8], ranges: [Range<u8>; 3], frame: &SharedFrame) -> Self {
        // A mistake here can only name other bytes of the same frame, or
        // none at all. The frame's length fits in u32.
        let start = wire.as_ptr().addr().wrapping_sub(frame.as_ptr().addr());
        Self(Run::Window {
            frame: Arc::clone(frame),
            start: start as u32,
            ranges,
        })
    }

    pub(super) fn variable(
        wire: &[u8],
        ranges: Vec<Range<u32>>,
        field: Option<std::num::NonZeroU32>,
    ) -> Option<Self> {
        let end = ranges.last()?.end as usize;
        let wire = wire[..end].to_vec();
        Some(Self(Run::Variable(Arc::new(Variable {
            field,
            wire,
            ranges,
        }))))
    }

    // Both inline and shared fixed records were validated by the decoder.
    #[inline]
    pub(crate) fn fixed_records(&self) -> Option<(&[u8], u16, u8)> {
        match &self.0 {
            Run::Inline {
                wire,
                len,
                width,
                prefix,
            } => Some((&wire[..usize::from(*len)], u16::from(*width), *prefix)),
            Run::Fixed {
                wire,
                width,
                prefix,
                ..
            } => Some((wire, *width, *prefix)),
            Run::Short { .. } | Run::Window { .. } | Run::Variable(_) => None,
        }
    }

    #[inline]
    pub(crate) fn ranges(&self) -> Option<(&[u8], &[Range<u32>])> {
        match &self.0 {
            Run::Variable(v) => Some((&v.wire, &v.ranges)),
            _ => None,
        }
    }

    pub(crate) fn len(&self) -> usize {
        match &self.0 {
            Run::Inline { len, width, .. } => usize::from(len / width),
            Run::Fixed { count, .. } => *count as usize,
            Run::Short { ranges, .. } | Run::Window { ranges, .. } => {
                ranges.iter().filter(|range| range.start != 0).count()
            }
            Run::Variable(values) => values.ranges.len(),
        }
    }

    #[inline]
    pub(crate) fn get(&self, index: usize) -> Option<&[u8]> {
        match &self.0 {
            Run::Inline {
                wire,
                len,
                width,
                prefix,
            } => {
                let start = index.checked_mul(usize::from(*width))?;
                if start >= usize::from(*len) {
                    return None;
                }
                wire.get(start + usize::from(*prefix)..start + usize::from(*width))
            }
            Run::Fixed {
                wire,
                width,
                prefix,
                count,
            } => {
                if index >= *count as usize {
                    return None;
                }
                let width = usize::from(*width);
                // count * width == wire.len(), so the range fits in usize.
                let start = index * width;
                wire.get(start + usize::from(*prefix)..start + width)
            }
            Run::Short { wire, ranges, .. } => {
                let range = ranges.get(index).filter(|range| range.start != 0)?;
                wire.get(range.start as usize..range.end as usize)
            }
            Run::Window {
                frame,
                start,
                ranges,
            } => {
                let range = ranges.get(index).filter(|range| range.start != 0)?;
                frame
                    .get(*start as usize..)?
                    .get(range.start as usize..range.end as usize)
            }
            Run::Variable(values) => {
                let range = values.ranges.get(index)?;
                values.wire.get(range.start as usize..range.end as usize)
            }
        }
    }

    // Fixed and short runs retain all headers. Gathered variable runs
    // hold only payloads. Require canonical(number) before forwarding.
    #[inline]
    pub(super) fn storage(&self) -> &[u8] {
        match &self.0 {
            Run::Variable(v) => &v.wire,
            Run::Fixed { wire, .. } | Run::Short { wire, .. } => wire,
            Run::Window {
                frame,
                start,
                ranges,
            } => {
                let end = ranges.iter().map(|range| range.end).max().unwrap_or(0);
                &frame[*start as usize..][..usize::from(end)]
            }
            Run::Inline { wire, len, .. } => &wire[..usize::from(*len)],
        }
    }

    pub(super) fn canonical(&self, number: u32) -> Option<&[u8]> {
        match &self.0 {
            Run::Variable(v) => {
                (v.field.map(std::num::NonZeroU32::get) == Some(number)).then_some(&v.wire)
            }
            Run::Short {
                canonical: false, ..
            } => None,
            _ => {
                // An array may have been copied to a different field. The
                // complete single-byte tag must match the destination.
                let wire = self.storage();
                let tag = *wire.first()?;
                (tag < 128 && u32::from(tag) == (number << 3) | crate::wire::WIRE_LEN)
                    .then_some(wire)
            }
        }
    }

    #[cfg(test)]
    pub(super) fn owner(&self) -> usize {
        match &self.0 {
            Run::Inline { wire, .. } => wire.as_ptr().addr(),
            Run::Fixed { wire, .. } | Run::Short { wire, .. } => wire.as_ptr().addr(),
            Run::Window { frame, start, .. } => frame.as_ptr().addr() + *start as usize,
            Run::Variable(values) => values.wire.as_ptr().addr(),
        }
    }
}

// Generated readers can use immutable data directly. Mutation or raw slot
// access materializes independent slots once. Keep the original data live
// through edits and fusion, including while the slot vector grows.
#[derive(Debug)]
pub struct ArrayItems(Storage);

#[derive(Debug)]
enum Storage {
    Plain(SharedSlots<FieldKind>),
    Parsed {
        run: ByteRun,
        edits: OnceLock<Box<SharedSlots<FieldKind>>>,
    },
}

impl From<Vec<FieldKind>> for ArrayItems {
    fn from(items: Vec<FieldKind>) -> Self {
        Self(Storage::Plain(items.into()))
    }
}

impl ArrayItems {
    // A generated clone of a manually populated array must own each
    // payload. Copy the complete set into the same indexed layout as a
    // variable-length parse. Fall back on any non-byte or null slot.
    pub(super) fn from_headers(source: &[FieldKind]) -> Option<Self> {
        if source.len() > u32::MAX as usize {
            return None;
        }
        let values = source.iter().map(|slot| {
            match slot {
                // SAFETY: the borrowed source array retains every non-null
                // header until cloning has completed.
                FieldKind::Bytes(p) => unsafe { p.as_ref() }.map(Vec::as_slice),
                FieldKind::Inline(value) => Some(value.as_slice()),
                _ => None,
            }
        });
        let total = values
            .clone()
            .try_fold(0usize, |n, bytes| n.checked_add(bytes?.len()))?;
        if total == 0 {
            return Some(vec![FieldKind::Bytes(&super::arena::EMPTY_BYTES); source.len()].into());
        }
        if total > u32::MAX as usize {
            return None;
        }
        let mut wire = Vec::with_capacity(total);
        let mut ranges = Vec::with_capacity(source.len());
        for value in values {
            let start = wire.len() as u32;
            wire.extend_from_slice(value?);
            ranges.push(start..wire.len() as u32);
        }
        Some(Self::parsed(ByteRun(Run::Variable(Arc::new(Variable {
            field: None,
            wire,
            ranges,
        })))))
    }

    #[inline(always)]
    pub(super) fn parsed(run: ByteRun) -> Self {
        Self(Storage::Parsed {
            run,
            edits: OnceLock::new(),
        })
    }

    #[inline]
    pub(crate) fn untouched(&self) -> Option<&ByteRun> {
        match &self.0 {
            Storage::Parsed { run, edits } if edits.get().is_none() => Some(run),
            _ => None,
        }
    }

    fn identity(slots: &SharedSlots<FieldKind>) -> usize {
        std::ptr::from_ref(slots).addr()
    }
    pub(super) fn indexed(&self, owner: usize, index: u32) -> Option<&[u8]> {
        match &self.0 {
            Storage::Parsed { run, edits } if owner == Self::identity(edits.get()?) => {
                run.get(index as usize)
            }
            _ => None,
        }
    }

    pub(super) fn clone_with(
        &self,
        copy_slots: impl FnOnce(&[FieldKind]) -> Vec<FieldKind>,
    ) -> Self {
        if let Some(run) = self.untouched() {
            return Self::parsed(run.clone());
        }
        let source_slots = self.slots();
        let source = source_slots.borrow();
        if matches!(source.first(), Some(FieldKind::Bytes(_))) {
            if let Some(copy) = Self::from_headers(&source) {
                return copy;
            }
        }
        let mut items = copy_slots(&source);
        if let Storage::Parsed { run, .. } = &self.0 {
            if items
                .iter()
                .any(|item| matches!(item, FieldKind::ByteIndex { .. }))
            {
                let old = Self::identity(source_slots);
                let slots = Box::new(SharedSlots::from(Vec::new()));
                let new = Self::identity(&slots);
                for item in &mut items {
                    if let FieldKind::ByteIndex { owner, .. } = item {
                        if *owner == old {
                            *owner = new;
                        }
                    }
                }
                *slots.borrow_mut() = items;
                return Self(Storage::Parsed {
                    run: run.clone(),
                    edits: OnceLock::from(slots),
                });
            }
        }
        items.into()
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        match self.untouched() {
            Some(run) => run.len(),
            None => self.borrow().len(),
        }
    }

    pub(crate) fn clear(&self) {
        match &self.0 {
            Storage::Plain(slots) => slots.borrow_mut().clear(),
            Storage::Parsed { edits, .. } => edits
                .get_or_init(|| Box::new(Vec::new().into()))
                .borrow_mut()
                .clear(),
        }
    }

    fn slots(&self) -> &SharedSlots<FieldKind> {
        match &self.0 {
            Storage::Plain(slots) => slots,
            Storage::Parsed { run, edits } => edits.get_or_init(|| {
                let slots = Box::new(SharedSlots::from(Vec::new()));
                let owner = Self::identity(&slots);
                // Each entry consumes at least one byte. The entire run
                // was checked to fit in u32 before constructing the index.
                // Most edits of a short run add to it.
                let mut items = Vec::with_capacity(run.len().next_multiple_of(4) + 4);
                items.extend((0..run.len()).map(|index| FieldKind::ByteIndex {
                    owner,
                    index: index as u32,
                }));
                *slots.borrow_mut() = items;
                slots
            }),
        }
    }

    pub fn borrow(&self) -> RwLockReadGuard<'_, Vec<FieldKind>> {
        self.slots().borrow()
    }

    pub fn borrow_mut(&self) -> RwLockWriteGuard<'_, Vec<FieldKind>> {
        self.slots().borrow_mut()
    }
}

#[cfg(test)]
mod replay_tests {
    use super::*;

    fn check_slots(items: &ArrayItems, expected: &[&[u8]]) {
        let slots = items.borrow();
        assert_eq!(slots.len(), expected.len());
        for (slot, want) in slots.iter().zip(expected) {
            let actual = match *slot {
                FieldKind::ByteIndex { owner, index } => items.indexed(owner, index),
                _ => None,
            };
            assert_eq!(actual, Some(*want));
        }
    }

    #[test]
    fn short_runs_distinguish_empty_values_from_unused_slots() {
        for count in 1..=3 {
            for canonical in [false, true] {
                let mut wire = Vec::new();
                let mut ranges = [const { 0..0 }; 3];
                for range in &mut ranges[..count] {
                    wire.push(10);
                    if !canonical {
                        wire.push(0x80);
                    }
                    wire.push(0);
                    let end = wire.len() as u8;
                    *range = end..end;
                }
                let run = ByteRun::short(&wire, ranges, count, canonical);
                assert_eq!(run.len(), count);
                assert_eq!(run.get(count - 1), Some(&[][..]));
                assert_eq!(run.get(count), None);
                assert_eq!(run.get(usize::MAX), None);
                assert_eq!(run.canonical(1), canonical.then_some(wire.as_slice()));
                assert_eq!(run.canonical(2), None);
            }
        }
    }

    #[test]
    fn windows_match_owned_runs_and_keep_only_their_frame() {
        let bytes = [8, 1, 10, 1, 1, 10, 0, 10, 2, 2, 3, 16, 1];
        let frame: SharedFrame = Arc::new(Arc::from(&bytes[..]));
        let owner = Arc::downgrade(&frame);
        let ranges = [2..3, 5..5, 7..9];
        let wire = &frame[2..11];
        let run = ByteRun::window(wire, ranges.clone(), &frame);
        let owned = ByteRun::short(wire, ranges, 3, true);
        drop(frame);
        let copy = run.clone();
        drop(run);
        assert_eq!(copy.len(), 3);
        for i in 0..4 {
            assert_eq!(copy.get(i), owned.get(i));
        }
        assert_eq!(copy.storage(), &bytes[2..11]);
        assert_eq!(copy.canonical(1), owned.canonical(1));
        assert_eq!(copy.canonical(2), None);
        drop(copy);
        assert_eq!(owner.strong_count(), 0);
    }

    #[test]
    fn a_short_run_can_only_be_forwarded_with_its_original_tag() {
        let bytes = [10, 1, 1, 10, 2, 2, 3];
        let run = ByteRun::short(&bytes, [2..3, 5..7, 0..0], 2, true);
        assert_eq!(run.canonical(1), Some(&bytes[..]));
        assert_eq!(run.canonical(2), None);

        // The first byte alone cannot identify a multi-byte field number.
        let bytes = [130, 2, 1, 1];
        let run = ByteRun::short(&bytes, [3..4, 0..0, 0..0], 1, true);
        assert_eq!(run.canonical(16), None);
    }

    #[test]
    fn materialized_indices_survive_moves_and_clone_into_distinct_owners() {
        let fixed = [10, 1, 1, 10, 1, 2, 10, 1, 3];
        let short = [10, 1, 1, 10, 2, 2, 2, 10, 0];
        let source = [
            (ByteRun::fixed(&fixed, 2, 3, 3), [&[1][..], &[2], &[3]]),
            (
                ByteRun::short(&short, [2..3, 5..7, 9..9], 3, true),
                [&[1][..], &[2, 2], &[]],
            ),
        ];
        for (run, mut expected) in source {
            let original = ArrayItems::parsed(run);
            check_slots(&original, &expected);
            let moved = Box::new(original);
            moved.borrow_mut().swap(0, 2);
            expected.swap(0, 2);
            check_slots(&moved, &expected);
            let clone = moved.clone_with(<[FieldKind]>::to_vec);
            check_slots(&clone, &expected);
            if let Some(FieldKind::ByteIndex { owner, index }) = moved.borrow().first() {
                assert!(clone.indexed(*owner, *index).is_none());
            }
            moved.clear();
            drop(moved);
            check_slots(&clone, &expected);
        }
    }
}
