#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use super::collection::take;
use super::slots::SharedSlots;
use crate::string::ProtoString;
use std::fmt::Debug;
use std::sync::{OnceLock, RwLockReadGuard, RwLockWriteGuard};

use super::{
    Arena, FieldKind, KernelCodec, RawMap, kernel_collection_value_to_view, release_bytes,
    retain_bytes,
};

#[derive(Clone, Copy, Debug)]
pub struct InnerMapMut<'msg> {
    pub raw: RawMap,
    pub arena: &'msg Arena,
}

impl<'msg> InnerMapMut<'msg> {
    pub fn new(raw: RawMap, arena: &'msg Arena) -> Self {
        Self { raw, arena }
    }
}

pub fn empty_map<K: crate::map::MapKey, V: crate::map::MapValue>()
-> crate::map::MapView<'static, K, V> {
    crate::map::MapView::from_slice(&[])
}

pub(crate) fn kernel_key_bytes<K: 'static>(key: K) -> Vec<u8> {
    let key: &mut dyn std::any::Any = &mut Some(key);
    if let Some(k) = take::<ProtoString>(key) {
        k.into_vec()
    } else if let Some(k) = take::<i32>(key) {
        k.to_le_bytes().to_vec()
    } else if let Some(k) = take::<i64>(key) {
        k.to_le_bytes().to_vec()
    } else if let Some(k) = take::<u32>(key) {
        k.to_le_bytes().to_vec()
    } else if let Some(k) = take::<u64>(key) {
        k.to_le_bytes().to_vec()
    } else if let Some(k) = take::<bool>(key) {
        vec![k as u8]
    } else {
        Vec::new()
    }
}

type Entry = (Vec<u8>, FieldKind);

/// A read-only index into the entry buffer. Positions are one-based so a
/// zero word is an empty bucket. The standard keyed hash avoids depending
/// on the distribution of arbitrary protobuf key bytes.
#[derive(Clone, Debug)]
struct KeyIndex {
    hash: std::collections::hash_map::RandomState,
    slots: Vec<usize>,
    unique: usize,
}

impl KeyIndex {
    fn new(items: &[Entry]) -> Self {
        let mut index = Self {
            hash: std::collections::hash_map::RandomState::new(),
            slots: vec![0; (items.len() + items.len().div_ceil(2)).next_power_of_two()],
            unique: 0,
        };
        for (i, (key, _)) in items.iter().enumerate() {
            let slot = index.bucket(items, key);
            index.unique += usize::from(index.slots[slot] == 0);
            index.slots[slot] = i + 1;
        }
        index
    }

    #[inline(always)]
    fn bucket(&self, items: &[Entry], key: &[u8]) -> usize {
        use std::hash::{BuildHasher, Hasher};
        let mask = self.slots.len() - 1;
        // The index is built only for large maps and is at most 2/3
        // full. There is always an empty bucket to terminate the scan.
        #[allow(
            clippy::cast_possible_truncation,
            reason = "only the low bits select a bucket"
        )]
        let mut slot = {
            let mut state = self.hash.build_hasher();
            state.write(key);
            state.finish() as usize & mask
        };
        loop {
            let position = self.slots[slot];
            if position == 0 || items[position - 1].0 == key {
                return slot;
            }
            slot = (slot + 1) & mask;
        }
    }

    #[inline(always)]
    fn get(&self, items: &[Entry], key: &[u8]) -> Option<usize> {
        self.slots[self.bucket(items, key)].checked_sub(1)
    }
}

// At most 28 comparisons for a small map, with no table allocation.
const SMALL: usize = 8;

// Keep the final occurrence of each key in wire order. If there were
// no duplicates, the table already contains the final positions.
fn compact(entries: &mut Vec<Entry>, mut release: impl FnMut(FieldKind)) -> Option<KeyIndex> {
    if entries.len() <= SMALL {
        crate::map::retain_last_keys(entries, release, |a, b| same_key(a, b));
        return None;
    }
    let index = KeyIndex::new(entries);
    if index.unique == entries.len() {
        return Some(index);
    }
    let mut keep = vec![false; entries.len()];
    for position in index.slots.into_iter().filter(|&p| p != 0) {
        keep[position - 1] = true;
    }
    let mut keep = keep.into_iter();
    entries.retain(|(_, value)| {
        let live = keep.next().unwrap_or(false);
        if !live {
            release(*value);
        }
        live
    });
    None
}

/// Generated readers share the normalized parse directly. Raw access or a
/// first edit materializes one ordinary slot vector, just as for byte arrays.
#[derive(Debug)]
pub struct MapStorage {
    items: Vec<Entry>,
    index: Option<KeyIndex>,
    // Keep the lock out of the arena's inline child until raw access.
    slots: OnceLock<Box<SharedSlots<Entry>>>,
}

impl From<Vec<Entry>> for MapStorage {
    fn from(items: Vec<Entry>) -> Self {
        Self {
            items: Vec::new(),
            index: None,
            slots: OnceLock::from(Box::new(SharedSlots::from(items))),
        }
    }
}

impl MapStorage {
    pub(super) fn parsed(mut items: Vec<Entry>) -> Self {
        // Decoded values belong to the arena and need no per-entry
        // release. Common case: normalization built a complete index.
        let index = compact(&mut items, |_| {})
            .or_else(|| (items.len() > SMALL).then(|| KeyIndex::new(&items)));
        Self {
            items,
            index,
            slots: OnceLock::new(),
        }
    }

    fn slots(&self) -> &SharedSlots<Entry> {
        self.slots
            .get_or_init(|| Box::new(self.items.clone().into()))
    }

    pub fn borrow(&self) -> RwLockReadGuard<'_, Vec<Entry>> {
        self.slots().borrow()
    }
    pub fn borrow_mut(&self) -> RwLockWriteGuard<'_, Vec<Entry>> {
        self.slots().borrow_mut()
    }

    #[inline]
    pub(crate) fn read(&self) -> MapRead<'_> {
        match self.slots.get() {
            None => MapRead::Parsed(&self.items),
            Some(slots) => MapRead::Raw(slots.borrow()),
        }
    }

    pub(super) fn clone_with(&self, copy: impl Fn(FieldKind) -> FieldKind) -> Self {
        let entries = self.read();
        let items: Vec<_> = entries.iter().map(|(k, v)| (k.clone(), copy(*v))).collect();
        // Keys and positions are unchanged. The copied index owns no
        // references into the old vector or its backing arena.
        match entries {
            MapRead::Parsed(_) => Self {
                items,
                index: self.index.clone(),
                slots: OnceLock::new(),
            },
            MapRead::Raw(_) => items.into(),
        }
    }

    pub(super) fn finish(&self, release: impl FnMut(FieldKind)) {
        drop(compact(&mut self.borrow_mut(), release));
    }

    #[inline]
    pub(crate) fn lookup(&self, key: &[u8]) -> Option<FieldKind> {
        if self.slots.get().is_some() {
            return self.raw_lookup(key);
        }
        if let Some(index) = &self.index {
            return Some(self.items[index.get(&self.items, key)?].1);
        }
        scan(&self.items, key)
    }

    #[inline(never)]
    fn raw_lookup(&self, key: &[u8]) -> Option<FieldKind> {
        scan(&self.borrow(), key)
    }

    pub(crate) fn clear(&self) {
        self.slots
            .get_or_init(|| Box::new(Vec::new().into()))
            .borrow_mut()
            .clear();
    }
}

// Avoid a whole-slice comparison on obvious misses in linear scans.
#[inline]
fn same_key(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.first() == b.first() && a.last() == b.last() && a == b
}

#[inline]
fn scan(entries: &[Entry], key: &[u8]) -> Option<FieldKind> {
    entries
        .iter()
        .rev()
        .find(|(k, _)| same_key(k, key))
        .map(|(_, v)| *v)
}

pub(crate) enum MapRead<'a> {
    Parsed(&'a [Entry]),
    Raw(RwLockReadGuard<'a, Vec<Entry>>),
}

impl std::ops::Deref for MapRead<'_> {
    type Target = [Entry];
    fn deref(&self) -> &[Entry] {
        match self {
            Self::Parsed(items) => items,
            Self::Raw(items) => items,
        }
    }
}

impl MapRead<'_> {
    fn unique_len(&self) -> usize {
        if matches!(self, Self::Parsed(_)) {
            return self.len();
        }
        if self.len() > SMALL {
            return KeyIndex::new(self).unique;
        }
        let mut len = 0;
        self.visit(|_| len += 1);
        len
    }

    #[inline]
    pub(crate) fn visit(&self, mut emit: impl FnMut(&Entry)) {
        if let Self::Parsed(items) = self {
            items.iter().for_each(emit);
            return;
        }
        let index = (self.len() > SMALL).then(|| KeyIndex::new(self));
        let unique = index.as_ref().is_some_and(|v| v.unique == self.len());
        for (i, item) in self.iter().enumerate() {
            let live = if unique {
                true
            } else if let Some(index) = &index {
                index.get(self, &item.0) == Some(i)
            } else {
                self[i + 1..].iter().all(|(k, _)| k != &item.0)
            };
            if live {
                emit(item);
            }
        }
    }
}

pub(crate) fn kernel_map_len(raw: RawMap) -> usize {
    // SAFETY: the caller keeps its map alive for this read.
    unsafe { (*raw).entries.read().unique_len() }
}

pub(crate) fn kernel_map_insert<K: 'static, V: 'static>(
    raw: RawMap,
    key: K,
    value: V,
    arena: Option<&Arena>,
    kernel_codec: Option<KernelCodec<'_, V>>,
) -> bool {
    let kb = kernel_key_bytes(key);
    // SAFETY: the map mutator retains its arena throughout insertion.
    let map = unsafe { &*raw };
    let fk = super::collection::store(
        value,
        kernel_codec,
        arena,
        || map.owner(),
        |bytes| FieldKind::Bytes(retain_bytes(&map.strs, bytes.into_vec())),
    );
    {
        let mut entries = map.entries.borrow_mut();
        if let Some(e) = entries.iter_mut().rev().find(|(k, _)| *k == kb) {
            let old = std::mem::replace(&mut e.1, fk);
            drop(entries);
            kernel_map_release_value(raw, old);
            false
        } else {
            entries.push((kb, fk));
            true
        }
    }
}

pub(crate) fn kernel_map_release_value(raw: RawMap, kind: FieldKind) {
    // SAFETY: callers hold a live arena-owned raw map while replacing or removing its entry.
    unsafe { release_bytes(&(*raw).strs, kind) };
}

#[inline(always)]
pub(crate) unsafe fn kernel_map_get_bytes<'msg, V>(
    raw: RawMap,
    kb: &[u8],
    kernel_codec: Option<KernelCodec<'_, V>>,
) -> Option<crate::proxied::View<'msg, V>>
where
    V: crate::proxied::Proxied + 'static,
{
    unsafe {
        let fk = (*raw).entries.lookup(kb)?;
        kernel_collection_value_to_view::<V>(fk, kernel_codec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_reads_match_last_occurrence_across_key_lengths_and_edits() {
        use std::collections::BTreeMap;

        let mut model = BTreeMap::new();
        let mut source = Vec::new();
        for n in 0..=if cfg!(miri) { 12 } else { 96 } {
            for suffix in [0_u8, 1, 127, 128, 255] {
                let mut key = vec![0; n];
                if let Some(last) = key.last_mut() {
                    *last = suffix;
                }
                source.push(key);
            }
        }
        let entries = source
            .iter()
            .chain(source.iter().rev().step_by(3))
            .enumerate()
            .map(|(i, key)| {
                model.insert(key.clone(), i as u64);
                (key.clone(), FieldKind::U64(i as u64))
            })
            .collect();
        let map = MapStorage::parsed(entries);
        let mut expected: Vec<_> = model.values().copied().collect();
        expected.sort_unstable();
        let check = || {
            for (key, &expected) in model.iter().rev() {
                assert!(matches!(map.lookup(key),Some(FieldKind::U64(n)) if n==expected));
            }
            assert!(map.lookup(&[255, 255, 255]).is_none());
            assert_eq!(map.read().unique_len(), model.len());
            let mut actual = Vec::new();
            map.read().visit(|(_, value)| {
                if let FieldKind::U64(n) = value {
                    actual.push(*n)
                }
            });
            assert_eq!(actual, expected);
        };
        check();
        assert!(map.slots.get().is_none());
        // Raw handles retain the same guard and entry types after a parse.
        let raw: RwLockReadGuard<'_, Vec<(Vec<u8>, FieldKind)>> = map.borrow();
        assert_eq!(raw.len(), model.len());
        drop(raw);
        check();
        map.borrow_mut().push((vec![], FieldKind::U64(u64::MAX)));
        assert!(matches!(map.lookup(&[]), Some(FieldKind::U64(u64::MAX))));
        assert_eq!(map.read().unique_len(), model.len());
        assert!(map.borrow_mut().pop().is_some());
        check();
        map.clear();
        assert!(map.read().is_empty());
    }

    #[test]
    fn cloned_maps_keep_independent_values_and_valid_positions() {
        let original = MapStorage::parsed(
            (0..32u8)
                .map(|k| (vec![k], FieldKind::I32(i32::from(k))))
                .collect(),
        );
        let copy = original.clone_with(|value| match value {
            FieldKind::I32(n) => FieldKind::I32(n + 10),
            _ => value,
        });
        original.clear();
        drop(original);
        assert!(copy.slots.get().is_none());
        assert!(copy.index.is_some());
        for key in 0..32u8 {
            assert!(
                matches!(copy.lookup(&[key]), Some(FieldKind::I32(n)) if n == i32::from(key) + 10)
            );
        }
        copy.borrow_mut().push((vec![0], FieldKind::I32(99)));
        let edited = copy.clone_with(|value| value);
        copy.clear();
        assert!(matches!(edited.lookup(&[0]), Some(FieldKind::I32(99))));
        assert_eq!(edited.read().unique_len(), 32);
        assert_eq!(edited.read().len(), 33);
    }

    #[test]
    fn small_map_scans_compare_the_whole_key() {
        let map = MapStorage::parsed(vec![
            (vec![], FieldKind::U64(1)),
            (vec![0], FieldKind::U64(2)),
            (vec![0, 0], FieldKind::U64(3)),
            (vec![0, 1, 0], FieldKind::U64(4)),
            (vec![0, 255, 0], FieldKind::U64(5)),
            (vec![0, 1, 0], FieldKind::U64(6)),
        ]);
        let check = || {
            assert_eq!(map.read().unique_len(), 5);
            for (key, expected) in [
                (&[][..], 1),
                (&[0], 2),
                (&[0, 0], 3),
                (&[0, 255, 0], 5),
                (&[0, 1, 0], 6),
            ] {
                assert!(matches!(map.lookup(key), Some(FieldKind::U64(n)) if n==expected));
            }
            assert!(map.lookup(&[0, 2, 0]).is_none());
        };
        check();
        drop(map.borrow());
        check();
    }
}
