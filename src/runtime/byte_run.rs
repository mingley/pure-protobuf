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
    Fixed {
        wire: Arc<[u8]>,
        count: u32,
        width: u16,
        prefix: u8,
    },
    Variable(Arc<Variable>),
}

#[derive(Debug)]
struct Variable {
    wire: Vec<u8>,
    ranges: Vec<Range<u32>>,
}

impl ByteRun {
    pub(super) fn fixed(wire: &[u8], prefix: usize, width: usize, count: usize) -> Self {
        // One-byte tags plus at most two bytes of LEN keep width < 16 KiB + 3.
        debug_assert!(width <= u16::MAX as usize && prefix <= 3);
        debug_assert!(wire.len() <= u32::MAX as usize && wire.len() == count * width);
        Self(Run::Fixed {
            wire: Arc::from(wire),
            count: count as u32,
            width: width as u16,
            prefix: prefix as u8,
        })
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
        Self(Run::Variable(Arc::new(Variable { wire, ranges })))
    }

    pub(super) fn variable(wire: &[u8], ranges: Vec<Range<u32>>) -> Option<Self> {
        let end = ranges.last()?.end as usize;
        let wire = wire[..end].to_vec();
        Some(Self(Run::Variable(Arc::new(Variable { wire, ranges }))))
    }

    pub(crate) fn len(&self) -> usize {
        match &self.0 {
            Run::Fixed { count, .. } => *count as usize,
            Run::Variable(values) => values.ranges.len(),
        }
    }

    #[inline]
    pub(crate) fn get(&self, index: usize) -> Option<&[u8]> {
        match &self.0 {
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
            Run::Variable(values) => {
                let range = values.ranges.get(index)?;
                values.wire.get(range.start as usize..range.end as usize)
            }
        }
    }

    pub(super) fn canonical(&self, number: u32) -> Option<&[u8]> {
        let Run::Fixed { wire, .. } = &self.0 else {
            return None;
        };
        (wire.first().copied().map(u32::from) == Some((number << 3) | crate::wire::WIRE_LEN))
            .then_some(wire)
    }

    pub(super) fn owner(&self) -> usize {
        match &self.0 {
            Run::Fixed { wire, .. } => wire.as_ptr().addr(),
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
            let FieldKind::Bytes(p) = slot else {
                return None;
            };
            // SAFETY: the borrowed source array retains every non-null
            // header until cloning has completed.
            unsafe { p.as_ref() }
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
            wire,
            ranges,
        })))))
    }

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

    pub(super) fn indexed(&self, owner: usize, index: u32) -> Option<&[u8]> {
        match &self.0 {
            Storage::Parsed { run, .. } if owner == run.owner() => run.get(index as usize),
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
        let source = self.borrow();
        if matches!(source.first(), Some(FieldKind::Bytes(_))) {
            if let Some(copy) = Self::from_headers(&source) {
                return copy;
            }
        }
        let items = copy_slots(&source);
        if let Storage::Parsed { run, .. } = &self.0 {
            if items
                .iter()
                .any(|item| matches!(item, FieldKind::ByteIndex { .. }))
            {
                return Self(Storage::Parsed {
                    run: run.clone(),
                    edits: OnceLock::from(Box::new(items.into())),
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
                let owner = run.owner();
                // Each entry consumes at least one byte. The entire run
                // was checked to fit in u32 before constructing the index.
                let items: Vec<_> = (0..run.len())
                    .map(|index| FieldKind::ByteIndex {
                        owner,
                        index: index as u32,
                    })
                    .collect();
                Box::new(items.into())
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
