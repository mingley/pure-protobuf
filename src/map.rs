//! Map field storage and views.
use crate::deferred::{ColdSlot, Deferred};
use crate::internal::SealedInternal;
use crate::proxied::{AsMut, AsView, IntoMut, IntoProxied, IntoView, MutProxied, Proxied};
use crate::rt::MemoCell as OnceLock;
use crate::string::ProtoString;
#[cfg(not(pbrs_std))]
use alloc::{boxed::Box, vec::Vec};
use core::fmt;
use core::hash::{BuildHasher, Hash, Hasher};

/// Entry count at which lookups, unique length, iteration and insertion switch
/// from a linear scan to the hash index. Smaller maps never allocate one.
const INDEX_THRESHOLD: usize = 16;

/// Protobuf keys can come from an untrusted peer, so the hash is keyed.
#[cfg(pbrs_std)]
type KeyHash = std::collections::hash_map::RandomState;

/// The alloc-only profile has no entropy source. Mix in an address, which
/// differs between maps and, where the platform randomizes them, between runs.
#[cfg(not(pbrs_std))]
#[derive(Clone)]
struct KeyHash(u64);

#[cfg(not(pbrs_std))]
impl KeyHash {
    fn new() -> Self {
        let probe = Box::new(0_u8);
        Self(core::ptr::from_ref(&*probe).addr() as u64)
    }
}

#[cfg(not(pbrs_std))]
#[allow(
    deprecated,
    reason = "core has no other keyed hasher without a new dependency"
)]
impl core::hash::BuildHasher for KeyHash {
    type Hasher = core::hash::SipHasher;
    fn build_hasher(&self) -> Self::Hasher {
        core::hash::SipHasher::new_with_keys(self.0, 0x7062_7273_5f6d_6170)
    }
}

/// Open-addressed hash table from a unique key to its last wire position.
///
/// A slot holds a one-based position in `entries`, so zero is empty and keys
/// are never cloned. Every operation needs the entries it was built from.
/// Built on the first large-map access and maintained by `insert` and `remove`.
/// Any other mutation must drop it.
struct LastWinsIndex {
    hash: KeyHash,
    slots: Vec<usize>,
    unique: usize,
}

type LastWins = OnceLock<LastWinsIndex>;

impl LastWinsIndex {
    /// Index `entries` with room for `capacity` keys at two thirds full.
    fn new<K: MapKey, V>(entries: &[(K, V)], capacity: usize) -> Self {
        let capacity = capacity.max(entries.len()).max(INDEX_THRESHOLD);
        let mut index = Self {
            hash: KeyHash::new(),
            slots: alloc::vec![0; (capacity + capacity.div_ceil(2)).next_power_of_two()],
            unique: 0,
        };
        for (i, (key, _)) in entries.iter().enumerate() {
            let slot = index.slot_of(entries, key);
            index.unique += usize::from(index.slots[slot] == 0);
            index.slots[slot] = i + 1;
        }
        index
    }

    fn is_full(&self) -> bool {
        self.unique + 1 > self.slots.len() / 3 * 2
    }

    /// First slot to probe for a key.
    #[inline]
    fn home(&self, hash_key: impl FnOnce(&mut <KeyHash as BuildHasher>::Hasher)) -> usize {
        let mut state = self.hash.build_hasher();
        hash_key(&mut state);
        #[allow(
            clippy::cast_possible_truncation,
            reason = "only the low bits select a slot"
        )]
        let hash = state.finish() as usize;
        hash & (self.slots.len() - 1)
    }

    /// Slot holding the matching key, or the empty slot where it belongs.
    #[inline]
    fn probe<K, V>(
        &self,
        entries: &[(K, V)],
        mut slot: usize,
        matches: impl Fn(&K) -> bool,
    ) -> usize {
        // The table is never full, so an empty slot ends the scan.
        loop {
            let position = self.slots[slot];
            if position == 0 || matches(&entries[position - 1].0) {
                return slot;
            }
            slot = (slot + 1) & (self.slots.len() - 1);
        }
    }

    #[inline]
    fn slot_of<K: MapKey, V>(&self, entries: &[(K, V)], key: &K) -> usize {
        self.probe(entries, self.home(|state| key.hash_for_index(state)), |k| {
            k == key
        })
    }

    #[inline]
    fn get<K: MapKey, V>(&self, entries: &[(K, V)], key: &K) -> Option<usize> {
        self.slots[self.slot_of(entries, key)].checked_sub(1)
    }

    #[inline]
    fn get_query<K: MapKey, V>(&self, entries: &[(K, V)], key: &impl MapQuery<K>) -> Option<usize> {
        let home = self.home(|state| key.hash_key(state));
        self.slots[self.probe(entries, home, |k| key.eq_key(k))].checked_sub(1)
    }

    /// Empty a slot, moving later members of its probe run back into the gap.
    fn vacate<K: MapKey, V>(&mut self, entries: &[(K, V)], mut gap: usize) {
        let mask = self.slots.len() - 1;
        let mut slot = gap;
        loop {
            slot = (slot + 1) & mask;
            let position = self.slots[slot];
            if position == 0 {
                break;
            }
            let home = self.home(|state| entries[position - 1].0.hash_for_index(state));
            // The entry may move only if its home does not lie after the gap.
            if (slot.wrapping_sub(home) & mask) >= (slot.wrapping_sub(gap) & mask) {
                self.slots[gap] = position;
                gap = slot;
            }
        }
        self.slots[gap] = 0;
        self.unique -= 1;
    }
}

/// Whether a map with this many stored entries uses an index.
#[inline]
fn is_indexed<K: MapKey>(entries: usize) -> bool {
    K::INDEXED && entries >= INDEX_THRESHOLD
}

/// Returns the last-wins index when the map is large enough to amortize it.
/// Small maps always scan, so they never pay for an index build.
fn hot_index<'a, K: MapKey, V>(
    entries: &[(K, V)],
    index: Option<&'a LastWins>,
) -> Option<&'a LastWinsIndex> {
    if !is_indexed::<K>(entries.len()) {
        return None;
    }
    Some(index?.get_or_init(|| LastWinsIndex::new(entries, entries.len())))
}

/// Drop every entry that a later one with the same key shadows.
fn drop_shadowed<K, V>(entries: &mut Vec<(K, V)>, index: LastWinsIndex) {
    if index.unique == entries.len() {
        return;
    }
    let mut keep = alloc::vec![false; entries.len()];
    for position in index.slots.into_iter().filter(|&position| position != 0) {
        keep[position - 1] = true;
    }
    let mut keep = keep.into_iter();
    entries.retain(|_| keep.next().unwrap_or(true));
}

/// Compact a small map in place while preserving last-occurrence order.
/// The caller releases any external storage associated with each old value.
pub(crate) fn retain_last_keys<K, V>(
    entries: &mut Vec<(K, V)>,
    mut release: impl FnMut(V),
    same: impl Fn(&K, &K) -> bool,
) {
    for i in (0..entries.len().saturating_sub(1)).rev() {
        if entries[i + 1..]
            .iter()
            .any(|(key, _)| same(key, &entries[i].0))
        {
            let (_, value) = entries.remove(i);
            release(value);
        }
    }
}

fn scan_unique_len<K: MapKey, V>(v: &[(K, V)]) -> usize {
    let mut n = 0;
    for (i, (k, _)) in v.iter().enumerate() {
        if v.get(i + 1..)
            .is_some_and(|rest| rest.iter().all(|(k2, _)| k2 != k))
        {
            n += 1;
        }
    }
    n
}

fn unique_len<K: MapKey, V>(entries: &[(K, V)], index: Option<&LastWins>) -> usize {
    match hot_index(entries, index) {
        Some(idx) => idx.unique,
        None => scan_unique_len(entries),
    }
}

fn last_wins_pos<K: MapKey, V>(
    entries: &[(K, V)],
    index: Option<&LastWins>,
    key: &K,
) -> Option<usize> {
    match hot_index(entries, index) {
        Some(idx) => idx.get(entries, key),
        None => entries.iter().rposition(|(k, _)| k == key),
    }
}

/// [`last_wins_pos`] for a borrowed query, without building an owned key.
fn query_pos<K: MapKey, V>(
    entries: &[(K, V)],
    index: Option<&LastWins>,
    key: &impl MapQuery<K>,
) -> Option<usize> {
    match hot_index(entries, index) {
        Some(idx) => idx.get_query(entries, key),
        None => entries.iter().rposition(|(k, _)| key.eq_key(k)),
    }
}

/// Returns `true` if the key was newly inserted.
fn insert_entry<K: MapKey, V>(
    entries: &mut Vec<(K, V)>,
    index: Option<&mut LastWins>,
    key: K,
    value: V,
) -> bool {
    let Some(cell) = index.filter(|_| is_indexed::<K>(entries.len())) else {
        if let Some(i) = entries.iter().rposition(|(k, _)| k == &key) {
            entries[i].1 = value;
            return false;
        }
        entries.push((key, value));
        return true;
    };
    // Building here is amortized: later inserts keep the index current.
    cell.get_or_init(|| LastWinsIndex::new(entries, entries.len() * 2));
    let Some(idx) = cell.get_mut() else {
        return false;
    };
    let mut slot = idx.slot_of(entries, &key);
    if let Some(i) = idx.slots[slot].checked_sub(1) {
        entries[i].1 = value;
        return false;
    }
    if idx.is_full() {
        *idx = LastWinsIndex::new(entries, entries.len() * 2);
        slot = idx.slot_of(entries, &key);
    }
    entries.push((key, value));
    idx.slots[slot] = entries.len();
    idx.unique += 1;
    true
}

/// Remove every stored entry with this key and return the visible value.
///
/// Small maps keep the order of the remaining entries. Large maps move the
/// last entry into the gap, so a removal does not shift the whole map.
fn remove_entry<K: MapKey, V>(
    entries: &mut Vec<(K, V)>,
    index: Option<&mut LastWins>,
    key: &K,
) -> Option<V> {
    let Some(cell) = index.filter(|_| is_indexed::<K>(entries.len())) else {
        let position = entries.iter().rposition(|(k, _)| k == key)?;
        let removed = entries.remove(position);
        let mut i = 0;
        entries.retain(|(k, _)| {
            i += 1;
            i > position || k != key
        });
        return Some(into_value(removed));
    };
    cell.get_or_init(|| LastWinsIndex::new(entries, entries.len()))
        .get(entries, key)?;
    // Keep the cache absent until repair completes. A user key's Drop
    // may panic after entries change; a caught panic must not expose stale
    // positions.
    let mut idx = cell.take()?;
    if idx.unique != entries.len() {
        drop_shadowed(entries, idx);
        idx = LastWinsIndex::new(entries, entries.len());
    }
    let slot = idx.slot_of(entries, key);
    let position = idx.slots[slot].checked_sub(1)?;
    idx.vacate(entries, slot);
    let last = entries.len() - 1;
    if position != last {
        // Point the final entry's slot at the position it is about to take.
        let mask = idx.slots.len() - 1;
        let mut slot = idx.home(|state| entries[last].0.hash_for_index(state));
        while idx.slots[slot] != last + 1 {
            slot = (slot + 1) & mask;
        }
        idx.slots[slot] = position + 1;
    }
    let removed = entries.swap_remove(position);
    // Below the threshold only scans run, and they do not maintain an index.
    if is_indexed::<K>(entries.len()) {
        *cell = OnceLock::from(idx);
    }
    Some(into_value(removed))
}

/// Drop the key before moving the value into the return place: if key
/// destruction panics, the local value must still be dropped on unwind.
fn into_value<K, V>(entry: (K, V)) -> V {
    let (key, value) = entry;
    drop(key);
    value
}

/// Types allowed as map keys.
///
/// Every protobuf key type is indexed in large maps. A key type defined
/// elsewhere works too, but its lookups scan the entries.
pub trait MapKey: Clone + Ord + Eq + 'static {
    /// Whether [`Self::hash_for_index`] feeds the hasher. This and the method
    /// are provided rather than a `Hash` supertrait, which would break
    /// existing implementations of this trait.
    #[doc(hidden)]
    const INDEXED: bool = false;

    /// Equal keys must hash equally.
    #[doc(hidden)]
    fn hash_for_index<H: Hasher>(&self, _state: &mut H) {}
}

macro_rules! indexed_map_key {
    ($($key:ty),*) => {$(
        impl $crate::map::MapKey for $key {
            const INDEXED: bool = true;
            #[inline]
            fn hash_for_index<H: core::hash::Hasher>(&self, state: &mut H) {
                core::hash::Hash::hash(self, state);
            }
        }
    )*};
}
indexed_map_key!(i32, i64, u32, u64, bool, ProtoString);

/// Key argument for `MapView::get` / `MapMut::{get,insert,remove}`.
/// String keys also accept `String`, `&String`, and `&str`.
pub trait MapQuery<K: MapKey> {
    fn eq_key(&self, k: &K) -> bool;
    fn to_owned_key(&self) -> K;

    /// Convert this argument for insertion, reusing owned storage when possible.
    fn into_owned_key(self) -> K
    where
        Self: Sized,
    {
        self.to_owned_key()
    }

    fn key_bytes(&self) -> Vec<u8>;

    /// Hash exactly as the matching owned key does. Built-in queries avoid
    /// the temporary key that custom queries get by default.
    #[doc(hidden)]
    fn hash_key<H: Hasher>(&self, state: &mut H)
    where
        Self: Sized,
    {
        self.to_owned_key().hash_for_index(state);
    }

    /// Borrow the wire key for a lookup. Custom queries may still provide
    /// only `key_bytes`. Built-in queries can avoid a temporary allocation.
    #[doc(hidden)]
    #[inline(always)]
    fn with_key_bytes<R>(&self, f: impl FnOnce(&[u8]) -> R) -> R
    where
        Self: Sized,
    {
        f(&self.key_bytes())
    }
}

macro_rules! scalar_key_queries {
    ($key:ty, $encode:expr) => {
        impl MapQuery<$key> for $key {
            fn eq_key(&self, k: &$key) -> bool {
                self == k
            }
            fn to_owned_key(&self) -> $key {
                *self
            }
            fn hash_key<H: Hasher>(&self, state: &mut H) {
                self.hash(state);
            }
            fn key_bytes(&self) -> Vec<u8> {
                ($encode)(*self).to_vec()
            }
            #[inline(always)]
            fn with_key_bytes<R>(&self, f: impl FnOnce(&[u8]) -> R) -> R {
                f(&($encode)(*self))
            }
        }
        impl MapQuery<$key> for &$key {
            fn eq_key(&self, k: &$key) -> bool {
                *self == k
            }
            fn to_owned_key(&self) -> $key {
                **self
            }
            fn hash_key<H: Hasher>(&self, state: &mut H) {
                self.hash(state);
            }
            fn key_bytes(&self) -> Vec<u8> {
                ($encode)(**self).to_vec()
            }
            #[inline(always)]
            fn with_key_bytes<R>(&self, f: impl FnOnce(&[u8]) -> R) -> R {
                f(&($encode)(**self))
            }
        }
    };
}
scalar_key_queries!(i32, i32::to_le_bytes);
scalar_key_queries!(u32, u32::to_le_bytes);
scalar_key_queries!(i64, i64::to_le_bytes);
scalar_key_queries!(u64, u64::to_le_bytes);
fn bool_wire_key(key: bool) -> [u8; 1] {
    [u8::from(key)]
}
scalar_key_queries!(bool, bool_wire_key);

macro_rules! string_query_bytes {
    () => {
        fn hash_key<H: core::hash::Hasher>(&self, state: &mut H) {
            // `ProtoString` hashes its bytes.
            core::hash::Hash::hash(self.as_bytes(), state);
        }
        fn key_bytes(&self) -> Vec<u8> {
            self.as_bytes().to_vec()
        }
        #[inline(always)]
        fn with_key_bytes<R>(&self, f: impl FnOnce(&[u8]) -> R) -> R {
            f(self.as_bytes())
        }
    };
}

macro_rules! string_key_queries {
    ($key:ty) => {
        impl MapQuery<$key> for alloc::string::String {
            fn eq_key(&self, key: &$key) -> bool {
                self.as_bytes() == key.as_bytes()
            }
            fn to_owned_key(&self) -> $key {
                self.as_str().into()
            }
            fn into_owned_key(self) -> $key {
                self.into()
            }
            string_query_bytes!();
        }

        impl MapQuery<$key> for &alloc::string::String {
            fn eq_key(&self, key: &$key) -> bool {
                self.as_bytes() == key.as_bytes()
            }
            fn to_owned_key(&self) -> $key {
                self.as_str().into()
            }
            string_query_bytes!();
        }
    };
}
string_key_queries!(ProtoString);

impl MapQuery<ProtoString> for ProtoString {
    fn eq_key(&self, k: &ProtoString) -> bool {
        self == k
    }
    fn to_owned_key(&self) -> ProtoString {
        self.clone()
    }
    fn into_owned_key(self) -> ProtoString {
        self
    }
    string_query_bytes!();
}
impl MapQuery<ProtoString> for &ProtoString {
    fn eq_key(&self, k: &ProtoString) -> bool {
        *self == k
    }
    fn to_owned_key(&self) -> ProtoString {
        (*self).clone()
    }
    string_query_bytes!();
}
impl MapQuery<ProtoString> for &str {
    fn eq_key(&self, k: &ProtoString) -> bool {
        k.as_bytes() == self.as_bytes()
    }
    fn to_owned_key(&self) -> ProtoString {
        ProtoString::from(*self)
    }
    string_query_bytes!();
}
impl MapQuery<ProtoString> for &crate::string::ProtoStr {
    fn eq_key(&self, k: &ProtoString) -> bool {
        k.as_bytes() == self.as_bytes()
    }
    fn to_owned_key(&self) -> ProtoString {
        ProtoString::from(*self)
    }
    string_query_bytes!();
}

/// Types allowed as map values.
pub trait MapValue: Clone + 'static {}
impl<T: Clone + 'static> MapValue for T {}

/// Empty is an 8-byte null. Parse appends to a `Vec` (last-wins). Lookup uses a lazy index.
#[derive(Clone)]
pub struct Map<K: MapKey, V: MapValue>(Option<Box<MapInner<K, V>>>);

struct MapInner<K: MapKey, V: MapValue> {
    entries: Vec<(K, V)>,
    index: LastWins,
}

impl<K: MapKey, V: MapValue> MapInner<K, V> {
    /// Repeated merges append the same keys again. Without this, the map and
    /// its serialized form would grow with every merge.
    ///
    /// Distinct keys cost one scan for the newest key each time the vector
    /// doubles. Only when that key is a duplicate is the map compacted.
    #[cold]
    #[inline(never)]
    fn drop_shadowed_before_growth(&mut self) {
        let Some(((newest, _), older)) = self.entries.split_last() else {
            return;
        };
        if older.iter().all(|(key, _)| key != newest) {
            return;
        }
        if is_indexed::<K>(self.entries.len()) {
            let index = LastWinsIndex::new(&self.entries, self.entries.len());
            drop_shadowed(&mut self.entries, index);
        } else if self.entries.len() < INDEX_THRESHOLD {
            retain_last_keys(&mut self.entries, drop, PartialEq::eq);
        }
    }
}

impl<K: MapKey, V: MapValue> crate::rt::MergeStorage for Map<K, V> {
    fn merge_storage(&mut self, from: &Self) {
        if self.is_empty() {
            *self = from.clone();
            return;
        }
        for (key, value) in from.iter() {
            self.insert(key.clone(), value.clone());
        }
    }
}

/// Adopt a vector of entries in protobuf wire order, reusing its allocation.
/// Duplicate keys behave like entries added with [`Map::push_entry`]: only the
/// last value is visible. An empty vector uses the ordinary empty map
/// representation.
impl<K: MapKey, V: MapValue> From<Vec<(K, V)>> for Map<K, V> {
    fn from(entries: Vec<(K, V)>) -> Self {
        if entries.is_empty() {
            return Self::new();
        }
        Self(Some(Box::new(MapInner {
            entries,
            index: OnceLock::new(),
        })))
    }
}

impl<K: MapKey, V: MapValue> Clone for MapInner<K, V> {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            index: OnceLock::new(),
        }
    }
}

impl<K: MapKey, V: MapValue> Default for Map<K, V> {
    #[inline]
    fn default() -> Self {
        Self(None)
    }
}

impl<K: MapKey, V: MapValue + PartialEq> PartialEq for Map<K, V> {
    fn eq(&self, other: &Self) -> bool {
        if self.len() != other.len() {
            return false;
        }
        // Iteration yields each last-wins key once. Equal unique lengths and
        // matching every left entry also prove that the right has no extras.
        self.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}
impl<K: MapKey, V: MapValue + Eq> Eq for Map<K, V> {}

impl<K: MapKey, V: MapValue> Map<K, V> {
    #[inline]
    pub fn new() -> Self {
        Self(None)
    }

    pub fn as_view(&self) -> MapView<'_, K, V> {
        match self.0.as_deref() {
            Some(inner) => MapView {
                inner: Some(inner.entries.as_slice()),
                index: Some(&inner.index),
                #[cfg(pbrs_std)]
                raw: None,
                #[cfg(pbrs_std)]
                kernel_codec: None,
            },
            None => MapView::empty(),
        }
    }

    pub fn as_mut(&mut self) -> MapMut<'_, K, V> {
        let inner = self.ensure();
        MapMut {
            inner: Some(&mut inner.entries),
            index: Some(&mut inner.index),
            deferred: None,
            #[cfg(pbrs_std)]
            raw: None,
            #[cfg(pbrs_std)]
            kernel_codec: None,
            #[cfg(pbrs_std)]
            arena: None,
        }
    }

    #[inline]
    fn ensure(&mut self) -> &mut MapInner<K, V> {
        self.0.get_or_insert_with(|| {
            Box::new(MapInner {
                entries: Vec::new(),
                index: OnceLock::new(),
            })
        })
    }

    /// Append a parsed entry without scanning (protobuf last-wins).
    #[inline]
    pub fn push_entry(&mut self, key: K, value: V) {
        let inner = self.ensure();
        // A lookup during parsing is rare. Rebuild after it, not on every push.
        inner.index = OnceLock::new();
        if inner.entries.len() == inner.entries.capacity() {
            inner.drop_shadowed_before_growth();
        }
        inner.entries.push((key, value));
    }

    /// Returns `true` if the key was newly inserted.
    pub fn insert(&mut self, key: impl Into<K>, value: impl Into<V>) -> bool {
        let key = key.into();
        let value = value.into();
        let inner = self.ensure();
        insert_entry(&mut inner.entries, Some(&mut inner.index), key, value)
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        let inner = self.0.as_ref()?;
        let position = last_wins_pos(&inner.entries, Some(&inner.index), key)?;
        inner.entries.get(position).map(|(_, value)| value)
    }

    fn get_query(&self, key: impl MapQuery<K>) -> Option<&V> {
        let inner = self.0.as_ref()?;
        let position = query_pos(&inner.entries, Some(&inner.index), &key)?;
        inner.entries.get(position).map(|(_, value)| value)
    }

    /// Remove this key and return its value.
    ///
    /// Values that a later parsed duplicate replaced are discarded with it.
    /// The order of the remaining entries is unspecified.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let inner = self.0.as_mut()?;
        let removed = remove_entry(&mut inner.entries, Some(&mut inner.index), key)?;
        if inner.entries.is_empty() {
            self.0 = None;
        }
        Some(removed)
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, v)| v)
    }

    #[inline]
    pub fn len(&self) -> usize {
        let Some(inner) = self.0.as_ref() else {
            return 0;
        };
        unique_len(&inner.entries, Some(&inner.index))
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.as_ref().is_none_or(|inner| inner.entries.is_empty())
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }

    // Bulk transfer into a fresh generated map must visit the last
    // occurrence of each key in wire order, just like iter(). Move each
    // child arena exactly once instead of cloning all visible messages.
    #[cfg(pbrs_std)]
    pub(crate) fn into_unique_entries(self) -> Vec<(K, V)> {
        let Some(mut inner) = self.0 else {
            return Vec::new();
        };
        if is_indexed::<K>(inner.entries.len()) {
            let index = inner
                .index
                .take()
                .unwrap_or_else(|| LastWinsIndex::new(&inner.entries, inner.entries.len()));
            drop_shadowed(&mut inner.entries, index);
        } else {
            retain_last_keys(&mut inner.entries, drop, PartialEq::eq);
        }
        inner.entries
    }

    pub fn iter(&self) -> MapIter<'_, K, V> {
        match self.0.as_deref() {
            Some(inner) => {
                let items = inner.entries.as_slice();
                MapIter {
                    items,
                    index: hot_index(items, Some(&inner.index)),
                    i: 0,
                }
            }
            None => MapIter {
                items: &[],
                index: None,
                i: 0,
            },
        }
    }

    #[inline]
    pub fn pairs(&self) -> &[(K, V)] {
        self.0
            .as_deref()
            .map_or(&[], |inner| inner.entries.as_slice())
    }
}

impl<K: MapKey> Map<K, crate::ProtoBytes> {
    /// Retain a byte value's shared buffer without copying its payload.
    ///
    /// Lookup follows the same last-wins rules as [`MapView::get`].
    pub fn get_shared(&self, key: impl MapQuery<K>) -> Option<crate::ProtoBytes> {
        self.get_query(key).cloned()
    }
}

impl<K: MapKey + fmt::Debug, V: MapValue + fmt::Debug> fmt::Debug for Map<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

pub struct MapIter<'msg, K, V> {
    items: &'msg [(K, V)],
    index: Option<&'msg LastWinsIndex>,
    i: usize,
}

impl<'msg, K: MapKey, V> Iterator for MapIter<'msg, K, V> {
    type Item = (&'msg K, &'msg V);
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        // Indexed path yields the same last-occurrence order as the scan:
        // position `i` is yielded exactly when no later duplicate exists.
        if let Some(idx) = self.index {
            // The index has one entry per unique key. Equal cardinalities
            // prove that no wire entry was shadowed, so iteration is just a
            // borrowed slice walk, without a key search for every element.
            if idx.unique == self.items.len() {
                let (k, v) = self.items.get(self.i)?;
                self.i += 1;
                return Some((k, v));
            }
            while self.i < self.items.len() {
                let (k, v) = &self.items[self.i];
                let i = self.i;
                self.i += 1;
                if idx.get(self.items, k) == Some(i) {
                    return Some((k, v));
                }
            }
            return None;
        }
        while self.i < self.items.len() {
            let (k, v) = &self.items[self.i];
            self.i += 1;
            if self.items[self.i..].iter().all(|(k2, _)| k2 != k) {
                return Some((k, v));
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.items.len().saturating_sub(self.i);
        // Cardinality is already available in the shared index. Do not scan
        // keys just to reserve output: unindexed or duplicate-containing maps
        // retain conservative bounds.
        let unique = self.items.len() <= 1
            || self
                .index
                .is_some_and(|index| index.unique == self.items.len());
        (if unique { remaining } else { 0 }, Some(remaining))
    }
}

pub struct MapView<'msg, K: MapKey, V: MapValue> {
    inner: Option<&'msg [(K, V)]>,
    index: Option<&'msg LastWins>,
    #[cfg(pbrs_std)]
    raw: Option<crate::runtime::RawMap>,
    #[cfg(pbrs_std)]
    kernel_codec: Option<crate::runtime::KernelCodec<'msg, V>>,
}

impl<K: MapKey, V: MapValue> Clone for MapView<'_, K, V> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<K: MapKey, V: MapValue> Copy for MapView<'_, K, V> {}

impl<'msg, K: MapKey, V: MapValue> MapView<'msg, K, V> {
    #[inline]
    pub fn empty() -> Self {
        Self {
            inner: None,
            index: None,
            #[cfg(pbrs_std)]
            raw: None,
            #[cfg(pbrs_std)]
            kernel_codec: None,
        }
    }

    #[inline]
    pub fn from_slice(items: &'msg [(K, V)]) -> Self {
        if items.is_empty() {
            Self::empty()
        } else {
            Self {
                inner: Some(items),
                index: None,
                #[cfg(pbrs_std)]
                raw: None,
                #[cfg(pbrs_std)]
                kernel_codec: None,
            }
        }
    }

    #[doc(hidden)]
    /// # Safety
    /// `raw` must point to a live map with keys `K` and values `V`, owned by an
    /// arena that outlives `'msg`. No mutation may invalidate its borrowed data
    /// while this view or any view derived from it is live.
    #[cfg(pbrs_std)]
    pub unsafe fn from_raw(_private: crate::internal::Private, raw: crate::runtime::RawMap) -> Self
    where
        V: crate::internal::EntityType,
        V::Tag: crate::runtime::KernelCollectionValue<V>,
    {
        Self {
            inner: None,
            index: None,
            #[cfg(pbrs_std)]
            raw: Some(raw),
            #[cfg(pbrs_std)]
            kernel_codec: <V::Tag as crate::runtime::KernelCollectionValue<V>>::codec(),
        }
    }

    #[doc(hidden)]
    /// # Safety
    /// The same typed storage and lifetime requirements as [`Self::from_raw`]
    /// apply.
    #[cfg(pbrs_std)]
    pub unsafe fn from_raw_ptr(raw: crate::runtime::RawMap) -> Self
    where
        V: crate::internal::EntityType,
        V::Tag: crate::runtime::KernelCollectionValue<V>,
    {
        // SAFETY: the caller supplies the same typed map/lifetime contract as
        // from_raw; this alias only supplies its internal marker.
        unsafe { Self::from_raw(crate::internal::Private, raw) }
    }

    #[inline]
    pub fn get(self, key: impl MapQuery<K>) -> Option<crate::proxied::View<'msg, V>>
    where
        V: crate::proxied::Proxied + 'static,
    {
        #[cfg(pbrs_std)]
        if let Some(raw) = self.raw {
            return key.with_key_bytes(|kb| {
                // SAFETY: the map is borrowed for the returned view. The
                // temporary query bytes are only used during lookup.
                #[cfg(not(feature = "fixed-kernel"))]
                unsafe {
                    crate::runtime::kernel_map_get_bytes::<V>(raw, kb, self.kernel_codec)
                }
                // SAFETY: as above.
                #[cfg(feature = "fixed-kernel")]
                unsafe {
                    crate::runtime::kernel_map_get_bytes::<K, V>(raw, kb, self.kernel_codec)
                }
            });
        }
        let entries = self.inner?;
        let position = query_pos(entries, self.index, &key)?;
        entries
            .get(position)
            .map(|(_, value)| crate::proxied::AsView::as_view(value))
    }

    /// Returns true if the key is present, even when its value is the protobuf default.
    pub fn contains_key(self, key: impl MapQuery<K>) -> bool
    where
        V: crate::proxied::Proxied,
    {
        self.get(key).is_some()
    }

    pub fn len(self) -> usize {
        #[cfg(pbrs_std)]
        if let Some(raw) = self.raw {
            return crate::runtime::kernel_map_len(raw);
        }
        unique_len(self.inner.unwrap_or(&[]), self.index)
    }

    pub fn is_empty(self) -> bool {
        #[cfg(pbrs_std)]
        if self.raw.is_some() {
            return self.len() == 0;
        }
        self.inner.is_none_or(|v| v.is_empty())
    }

    pub fn keys(self) -> impl Iterator<Item = crate::proxied::View<'msg, K>> + 'msg
    where
        K: crate::proxied::Proxied + 'static,
        V: crate::proxied::Proxied + 'static,
    {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(self) -> impl Iterator<Item = crate::proxied::View<'msg, V>> + 'msg
    where
        K: crate::proxied::Proxied + 'static,
        V: crate::proxied::Proxied + 'static,
    {
        self.iter().map(|(_, v)| v)
    }

    #[inline]
    pub fn iter(self) -> MapViewIter<'msg, K, V>
    where
        K: crate::proxied::Proxied + 'static,
        V: crate::proxied::Proxied + 'static,
    {
        MapViewIter::from_view(self)
    }
}

impl<K: MapKey + fmt::Debug, V: MapValue + fmt::Debug> fmt::Debug for MapView<'_, K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapView").field("len", &self.len()).finish()
    }
}

pub struct MapMut<'msg, K: MapKey, V: MapValue> {
    inner: Option<&'msg mut Vec<(K, V)>>,
    index: Option<&'msg mut LastWins>,
    /// An absent field that the first write will create.
    deferred: Option<Deferred<'msg, Map<K, V>>>,
    #[cfg(pbrs_std)]
    raw: Option<crate::runtime::RawMap>,
    #[cfg(pbrs_std)]
    kernel_codec: Option<crate::runtime::KernelCodec<'msg, V>>,
    #[cfg(pbrs_std)]
    arena: Option<&'msg crate::runtime::Arena>,
}

impl<'msg, K: MapKey, V: MapValue> MapMut<'msg, K, V> {
    /// Edit an absent field. `open` runs before the first write.
    #[doc(hidden)]
    #[inline(always)]
    pub fn deferred(slot: &'msg mut ColdSlot, open: fn(&mut ColdSlot) -> &mut Map<K, V>) -> Self {
        Self {
            inner: None,
            index: None,
            deferred: Some(Deferred::new(slot, open)),
            #[cfg(pbrs_std)]
            raw: None,
            #[cfg(pbrs_std)]
            kernel_codec: None,
            #[cfg(pbrs_std)]
            arena: None,
        }
    }

    /// Create a deferred field before writing to it.
    #[inline(always)]
    fn open(&mut self) {
        if let Some(field) = self.deferred.take() {
            let inner = field.open().ensure();
            self.inner = Some(&mut inner.entries);
            self.index = Some(&mut inner.index);
        }
    }

    pub fn from_vec(inner: &'msg mut Vec<(K, V)>) -> Self {
        Self {
            inner: Some(inner),
            index: None,
            deferred: None,
            #[cfg(pbrs_std)]
            raw: None,
            #[cfg(pbrs_std)]
            kernel_codec: None,
            #[cfg(pbrs_std)]
            arena: None,
        }
    }

    #[doc(hidden)]
    /// # Safety
    /// `inner.raw` must be a live map with keys `K` and values `V`, owned by
    /// `inner.arena` for `'msg` and exclusively borrowed by this mutator.
    #[cfg(pbrs_std)]
    pub unsafe fn from_inner(
        _private: crate::internal::Private,
        inner: crate::runtime::InnerMapMut<'msg>,
    ) -> Self
    where
        V: crate::internal::EntityType,
        V::Tag: crate::runtime::KernelCollectionValue<V>,
    {
        Self {
            inner: None,
            index: None,
            deferred: None,
            #[cfg(pbrs_std)]
            raw: Some(inner.raw),
            #[cfg(pbrs_std)]
            kernel_codec: <V::Tag as crate::runtime::KernelCollectionValue<V>>::codec(),
            #[cfg(pbrs_std)]
            arena: Some(inner.arena),
        }
    }

    #[doc(hidden)]
    /// # Safety
    /// `raw` must be a live arena-owned map with keys `K` and values `V`.
    /// Its arena must outlive `'msg`; the map must be exclusively borrowed by
    /// this mutator, just as for [`Self::from_inner`].
    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    pub unsafe fn from_raw_inner(raw: crate::runtime::RawMap) -> Self
    where
        V: crate::internal::EntityType,
        V::Tag: crate::runtime::KernelCollectionValue<V>,
    {
        Self {
            inner: None,
            index: None,
            deferred: None,
            #[cfg(pbrs_std)]
            raw: Some(raw),
            #[cfg(pbrs_std)]
            kernel_codec: <V::Tag as crate::runtime::KernelCollectionValue<V>>::codec(),
            #[cfg(pbrs_std)]
            arena: None,
        }
    }

    fn drop_index(index: &mut Option<&mut LastWins>) {
        if let Some(lock) = index.as_mut() {
            **lock = OnceLock::new();
        }
    }

    /// Returns `true` if the key was newly inserted.
    pub fn insert(
        &mut self,
        key: impl MapQuery<K>,
        value: impl crate::proxied::IntoProxied<V>,
    ) -> bool
    where
        V: 'static,
    {
        let key = key.into_owned_key();
        let value = crate::proxied::IntoProxied::into_proxied(value, crate::internal::Private);
        self.insert_owned(key, value)
    }

    fn insert_owned(&mut self, key: K, value: V) -> bool
    where
        V: 'static,
    {
        self.open();
        if let Some(entries) = self.inner.as_mut() {
            return insert_entry(entries, self.index.as_deref_mut(), key, value);
        }
        #[cfg(pbrs_std)]
        if let Some(raw) = self.raw {
            #[cfg(not(feature = "fixed-kernel"))]
            return crate::runtime::kernel_map_insert(
                raw,
                key,
                value,
                self.arena,
                self.kernel_codec,
            );
            #[cfg(feature = "fixed-kernel")]
            if let Some(arena) = self.arena {
                // SAFETY: this has the only access to the map and its arena.
                return unsafe {
                    crate::runtime::kernel_map_insert(raw, key, value, arena, self.kernel_codec)
                };
            }
        }
        false
    }

    pub fn get(&self, key: impl MapQuery<K>) -> Option<crate::proxied::View<'_, V>>
    where
        V: crate::proxied::Proxied + 'static,
    {
        self.as_view().get(key)
    }

    /// Checks for a key without inserting a default value.
    pub fn contains_key(&self, key: impl MapQuery<K>) -> bool
    where
        V: crate::proxied::Proxied,
    {
        self.as_view().contains_key(key)
    }

    pub fn get_mut(&mut self, key: impl MapQuery<K>) -> Option<crate::proxied::Mut<'_, V>>
    where
        V: crate::message::Message + crate::proxied::MutProxied + 'static,
    {
        if let Some(v) = self.inner.as_mut() {
            return query_pos(v, self.index.as_deref(), &key)
                .and_then(|i| v.get_mut(i))
                .map(|(_, val)| crate::proxied::AsMut::as_mut(val));
        }
        #[cfg(pbrs_std)]
        if let (Some(raw), Some(arena)) = (self.raw, self.arena) {
            #[cfg(feature = "fixed-kernel")]
            // SAFETY: this map is exclusively borrowed for the returned proxy.
            return key.with_key_bytes(|kb| unsafe {
                crate::runtime::kernel_map_get_mut::<K, V>(raw, kb, arena, self.kernel_codec)
            });
            #[cfg(not(feature = "fixed-kernel"))]
            unsafe {
                let fk = key.with_key_bytes(|kb| (*raw).entries.lookup(kb));
                if let Some(crate::runtime::FieldKind::Msg(p)) = fk {
                    // SAFETY: this map is exclusively borrowed for the returned proxy.
                    return self.kernel_codec?.edit(p, arena);
                }
            }
        }
        None
    }

    /// Remove this key, returning whether it was present.
    ///
    /// Values that a later parsed duplicate replaced are discarded with it.
    /// The order of the remaining entries is unspecified.
    pub fn remove(&mut self, key: impl MapQuery<K>) -> bool {
        #[cfg(feature = "fixed-kernel")]
        if let (Some(raw), Some(arena)) = (self.raw, self.arena) {
            // SAFETY: this has the only access to the map and its arena.
            return key.with_key_bytes(|key| unsafe {
                crate::runtime::kernel_map_remove::<K, V>(raw, key, arena, self.kernel_codec)
            });
        }
        let key = key.to_owned_key();
        if let Some(entries) = self.inner.as_mut() {
            return remove_entry(entries, self.index.as_deref_mut(), &key).is_some();
        }
        #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
        if let Some(raw) = self.raw {
            let kb = crate::runtime::kernel_key_bytes(key);
            let mut removed = Vec::new();
            // SAFETY: this mutator exclusively borrows the live raw map.
            unsafe { &*raw }.entries.borrow_mut().retain(|(k, value)| {
                let keep = *k != kb;
                if !keep {
                    removed.push(*value);
                }
                keep
            });
            let found = !removed.is_empty();
            for value in removed {
                crate::runtime::kernel_map_release_value(raw, value);
            }
            return found;
        }
        false
    }

    pub fn copy_from<'a>(
        &mut self,
        src: impl IntoIterator<Item = (impl MapQuery<K> + 'a, impl crate::proxied::IntoProxied<V>)>,
    ) where
        V: crate::proxied::Proxied + 'static,
    {
        self.clear();
        for (k, v) in src {
            self.insert(k, v);
        }
    }

    pub fn len(&self) -> usize {
        #[cfg(pbrs_std)]
        if let Some(raw) = self.raw {
            return crate::runtime::kernel_map_len(raw);
        }
        unique_len(
            self.inner.as_deref().map_or(&[], |v| v.as_slice()),
            self.index.as_deref(),
        )
    }

    pub fn is_empty(&self) -> bool {
        #[cfg(pbrs_std)]
        if self.raw.is_some() {
            return self.len() == 0;
        }
        self.inner.as_ref().is_none_or(|v| v.is_empty())
    }

    /// Iterate over keys, each once.
    pub fn keys(&self) -> impl Iterator<Item = crate::proxied::View<'_, K>>
    where
        K: Proxied,
        V: Proxied,
    {
        self.as_view().keys()
    }

    /// Iterate over the visible value of each key.
    pub fn values(&self) -> impl Iterator<Item = crate::proxied::View<'_, V>>
    where
        K: Proxied,
        V: Proxied,
    {
        self.as_view().values()
    }

    #[cfg(pbrs_std)]
    pub fn clear(&mut self) {
        if let Some(v) = self.inner.as_mut() {
            v.clear();
            Self::drop_index(&mut self.index);
        } else if let Some(raw) = self.raw {
            #[cfg(not(feature = "fixed-kernel"))]
            // SAFETY: this has the only access to the map.
            unsafe {
                (*raw).entries.clear();
                (*raw).strs.borrow_mut().clear();
            }
            #[cfg(feature = "fixed-kernel")]
            if let Some(arena) = self.arena {
                // SAFETY: as above, and to its arena.
                unsafe { crate::runtime::kernel_map_clear(raw, arena) };
            }
        }
    }

    #[cfg(not(pbrs_std))]
    pub fn clear(&mut self) {
        if let Some(v) = self.inner.as_mut() {
            v.clear();
            Self::drop_index(&mut self.index);
        }
    }
}

impl<K: MapKey + fmt::Debug, V: MapValue + fmt::Debug> fmt::Debug for MapMut<'_, K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.inner.as_ref() {
            Some(v) => f.debug_list().entries(v.iter()).finish(),
            #[cfg(pbrs_std)]
            None if self.raw.is_some() => f.debug_struct("MapMut").field("raw", &self.raw).finish(),
            None => f.debug_list().finish(),
        }
    }
}

impl<K: MapKey, V: MapValue> SealedInternal for Map<K, V> {}
impl<K: MapKey, V: MapValue> Proxied for Map<K, V> {
    type View<'msg> = MapView<'msg, K, V>;
}
impl<K: MapKey, V: MapValue> MutProxied for Map<K, V> {
    type Mut<'msg> = MapMut<'msg, K, V>;
}
impl<K: MapKey, V: MapValue> AsView for Map<K, V> {
    type Proxied = Self;
    fn as_view(&self) -> MapView<'_, K, V> {
        Map::as_view(self)
    }
}
impl<K: MapKey, V: MapValue> AsMut for Map<K, V> {
    type MutProxied = Self;
    fn as_mut(&mut self) -> MapMut<'_, K, V> {
        Map::as_mut(self)
    }
}

impl<K: MapKey, V: MapValue> SealedInternal for MapView<'_, K, V> {}
impl<K: MapKey, V: MapValue> AsView for MapView<'_, K, V> {
    type Proxied = Map<K, V>;
    fn as_view(&self) -> MapView<'_, K, V> {
        *self
    }
}
impl<'msg, K: MapKey, V: MapValue> IntoView<'msg> for MapView<'msg, K, V> {
    fn into_view<'shorter>(self) -> MapView<'shorter, K, V>
    where
        'msg: 'shorter,
    {
        MapView {
            inner: self.inner,
            index: self.index,
            #[cfg(pbrs_std)]
            raw: self.raw,
            #[cfg(pbrs_std)]
            kernel_codec: self.kernel_codec,
        }
    }
}

impl<K: MapKey, V: MapValue> SealedInternal for MapMut<'_, K, V> {}
impl<K: MapKey, V: MapValue> AsView for MapMut<'_, K, V> {
    type Proxied = Map<K, V>;
    fn as_view(&self) -> MapView<'_, K, V> {
        MapView {
            inner: self.inner.as_ref().map(|v| v.as_slice()),
            index: self.index.as_deref(),
            #[cfg(pbrs_std)]
            raw: self.raw,
            #[cfg(pbrs_std)]
            kernel_codec: self.kernel_codec,
        }
    }
}
impl<K: MapKey, V: MapValue> AsMut for MapMut<'_, K, V> {
    type MutProxied = Map<K, V>;
    fn as_mut(&mut self) -> MapMut<'_, K, V> {
        self.open();
        MapMut {
            inner: self.inner.as_deref_mut(),
            index: self.index.as_deref_mut(),
            deferred: None,
            #[cfg(pbrs_std)]
            raw: self.raw,
            #[cfg(pbrs_std)]
            kernel_codec: self.kernel_codec,
            #[cfg(pbrs_std)]
            arena: self.arena,
        }
    }
}
impl<'msg, K: MapKey, V: MapValue> IntoView<'msg> for MapMut<'msg, K, V> {
    fn into_view<'shorter>(self) -> MapView<'shorter, K, V>
    where
        'msg: 'shorter,
    {
        MapView {
            inner: self.inner.map(|v| v.as_slice()),
            index: self.index.map(|i| &*i),
            #[cfg(pbrs_std)]
            raw: self.raw,
            #[cfg(pbrs_std)]
            kernel_codec: self.kernel_codec,
        }
    }
}
impl<'msg, K: MapKey, V: MapValue> IntoMut<'msg> for MapMut<'msg, K, V> {
    fn into_mut<'shorter>(self) -> MapMut<'shorter, K, V>
    where
        'msg: 'shorter,
    {
        MapMut {
            inner: self.inner,
            index: self.index,
            deferred: self.deferred,
            #[cfg(pbrs_std)]
            raw: self.raw,
            #[cfg(pbrs_std)]
            kernel_codec: self.kernel_codec,
            #[cfg(pbrs_std)]
            arena: self.arena,
        }
    }
}

impl<'msg, K: MapKey, V: MapValue> MapMut<'msg, K, V> {
    pub fn default_value(&self) -> V
    where
        V: Default,
    {
        V::default()
    }

    pub fn proto_put<KI: MapQuery<K>, VI: crate::proxied::IntoProxied<V>>(&mut self, pair: (KI, VI))
    where
        V: 'static,
    {
        self.insert(pair.0, pair.1);
    }
}

/// Iterator over map views in last-occurrence wire order.
///
/// Typed entries are borrowed and projected when yielded. Their size hint is
/// exact when the shared index proves every key unique, and conservative when
/// duplicate keys may be filtered during iteration.
pub struct MapViewIter<
    'msg,
    K: MapKey + crate::proxied::Proxied,
    V: MapValue + crate::proxied::Proxied,
> {
    storage: MapViewIterStorage<'msg, K, V>,
}

enum MapViewIterStorage<
    'msg,
    K: MapKey + crate::proxied::Proxied,
    V: MapValue + crate::proxied::Proxied,
> {
    // Typed views already borrow stable entries. Project values only when
    // yielded, without allocating a second collection of those same views.
    Typed(MapIter<'msg, K, V>),
    #[cfg(feature = "fixed-kernel")]
    Raw(crate::runtime::KernelMapIter<'msg, K, V>),
    // Arena storage keeps its established snapshot and lifetime handling.
    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    Raw(std::vec::IntoIter<(crate::proxied::View<'msg, K>, crate::proxied::View<'msg, V>)>),
}

impl<
    'msg,
    K: MapKey + crate::proxied::Proxied + 'static,
    V: MapValue + crate::proxied::Proxied + 'static,
> MapViewIter<'msg, K, V>
{
    #[inline]
    fn from_view(view: MapView<'msg, K, V>) -> Self {
        #[cfg(pbrs_std)]
        if let Some(raw) = view.raw {
            return Self::from_raw_view(view, raw);
        }
        let items = view.inner.unwrap_or(&[]);
        Self {
            storage: MapViewIterStorage::Typed(MapIter {
                items,
                index: if items.is_empty() {
                    None
                } else {
                    hot_index(items, view.index)
                },
                i: 0,
            }),
        }
    }

    // Keep the raw projection loop out of the small borrowed constructor.
    #[inline(never)]
    #[cfg(pbrs_std)]
    fn from_raw_view(view: MapView<'msg, K, V>, raw: crate::runtime::RawMap) -> Self {
        #[cfg(feature = "fixed-kernel")]
        // SAFETY: a raw map view borrows its map for 'msg.
        let items = unsafe { crate::runtime::kernel_map_iter::<K, V>(raw, view.kernel_codec) };
        #[cfg(not(feature = "fixed-kernel"))]
        let items = {
            let mut items = Vec::new();
            unsafe {
                let entries = (*raw).entries.read();
                items.reserve(entries.len());
                entries.visit(|(kb, fk)| {
                    // SAFETY: raw map views borrow their arena-owned keys for 'msg;
                    // safe callers cannot remove a key while a yielded view is live.
                    let key_bytes: &'msg [u8] = core::slice::from_raw_parts(kb.as_ptr(), kb.len());
                    let Some(k) = crate::runtime::kernel_bytes_to_view::<K>(key_bytes) else {
                        return;
                    };
                    let Some(v) = crate::runtime::kernel_collection_value_to_view::<V>(
                        *fk,
                        view.kernel_codec,
                    ) else {
                        return;
                    };
                    items.push((k, v));
                });
            }
            items.into_iter()
        };
        Self {
            storage: MapViewIterStorage::Raw(items),
        }
    }
}

impl<'msg, K, V> Iterator for MapViewIter<'msg, K, V>
where
    K: MapKey + crate::proxied::Proxied,
    V: MapValue + crate::proxied::Proxied,
{
    type Item = (crate::proxied::View<'msg, K>, crate::proxied::View<'msg, V>);
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.storage {
            MapViewIterStorage::Typed(iter) => iter.next().map(|(k, v)| {
                (
                    crate::proxied::AsView::as_view(k),
                    crate::proxied::AsView::as_view(v),
                )
            }),
            #[cfg(pbrs_std)]
            MapViewIterStorage::Raw(items) => items.next(),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match &self.storage {
            MapViewIterStorage::Typed(iter) => iter.size_hint(),
            #[cfg(pbrs_std)]
            MapViewIterStorage::Raw(items) => items.size_hint(),
        }
    }
}

impl<
    'msg,
    K: MapKey + crate::proxied::Proxied + 'static,
    V: MapValue + crate::proxied::Proxied + 'static,
> IntoIterator for MapView<'msg, K, V>
{
    type Item = (crate::proxied::View<'msg, K>, crate::proxied::View<'msg, V>);
    type IntoIter = MapViewIter<'msg, K, V>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        MapViewIter::from_view(self)
    }
}

impl<K: MapKey + crate::proxied::Proxied, V: MapValue + crate::proxied::Proxied>
    IntoProxied<Map<K, V>> for MapView<'_, K, V>
where
    for<'a> crate::proxied::View<'a, K>: Into<K>,
    for<'a> crate::proxied::View<'a, V>: crate::proxied::IntoProxied<V>,
{
    fn into_proxied(self, private: crate::internal::Private) -> Map<K, V> {
        let mut m = Map::new();
        for (k, v) in self {
            m.insert(
                k.into(),
                crate::proxied::IntoProxied::into_proxied(v, private),
            );
        }
        m
    }
}

impl<K: MapKey + crate::proxied::Proxied, V: MapValue + crate::proxied::Proxied>
    IntoProxied<Map<K, V>> for MapMut<'_, K, V>
where
    for<'a> crate::proxied::View<'a, K>: Into<K>,
    for<'a> crate::proxied::View<'a, V>: crate::proxied::IntoProxied<V>,
{
    fn into_proxied(self, private: crate::internal::Private) -> Map<K, V> {
        self.into_view().into_proxied(private)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unrelated_duplicate_fixture(n: usize) -> Vec<(i32, i32)> {
        let mut entries: Vec<_> = (0..n - 4).map(|i| (100 + i as i32, i as i32)).collect();
        entries.extend([(2, 20), (1, 10), (2, 21), (2, 22)]);
        entries
    }

    #[test]
    fn vector_entries_keep_their_storage_and_last_wins_order() {
        let empty = Map::<i32, i32>::from(Vec::with_capacity(64));
        assert!(empty.0.is_none());
        for n in [2, 20] {
            let mut entries: Vec<_> = (0..n).map(|key| (key, key * 10)).collect();
            entries.push((0, 99));
            let ptr = entries.as_ptr();
            let saved = entries.clone();
            let mut map = Map::from(entries);
            assert_eq!(map.pairs().as_ptr(), ptr);
            assert_eq!(map.pairs(), saved);
            assert_eq!(map.len(), n as usize);
            assert_eq!(map.get(&0), Some(&99));
            let keys: Vec<_> = map.keys().copied().collect();
            assert_eq!(keys, (1..n).chain([0]).collect::<Vec<_>>());
            assert!(!map.as_mut().insert(0, 100));
            assert_eq!(map.remove(&0), Some(100));
            assert_eq!(map.get(&0), None);
            assert_eq!(map.len(), n as usize - 1);
        }
    }

    #[test]
    fn owned_remove_keeps_unrelated_duplicate_winner() {
        let mut failures = Vec::new();
        for n in [4, 15, 16, 17, 64] {
            for warm in [false, true] {
                let mut map = Map::new();
                for (key, value) in unrelated_duplicate_fixture(n) {
                    map.push_entry(key, value);
                }
                assert_eq!(MapView::from_slice(map.pairs()).get(2), Some(22));
                if warm {
                    assert_eq!(map.get(&2), Some(&22));
                }
                assert_eq!(map.remove(&1), Some(10));
                let actual = map.get(&2).copied();
                if actual != Some(22) {
                    failures.push((n, warm, actual));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "unrelated winners changed: {failures:?}"
        );
    }

    #[test]
    fn typed_mut_remove_keeps_unrelated_duplicate_winner() {
        let mut failures = Vec::new();
        for n in [4, 15, 16, 17, 64] {
            for warm in [false, true] {
                let mut map = Map::new();
                for (key, value) in unrelated_duplicate_fixture(n) {
                    map.push_entry(key, value);
                }
                assert_eq!(MapView::from_slice(map.pairs()).get(2), Some(22));
                if warm {
                    assert_eq!(map.get(&2), Some(&22));
                }
                assert!(map.as_mut().remove(1));
                let actual = map.as_view().get(2);
                if actual != Some(22) {
                    failures.push((n, warm, actual));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "unrelated winners changed: {failures:?}"
        );
    }

    #[cfg(not(feature = "fixed-kernel"))]
    #[test]
    fn raw_mut_remove_keeps_unrelated_duplicate_winner() {
        let mut failures = Vec::new();
        for n in [4, 15, 16, 17, 64] {
            for warm in [false, true] {
                let arena = crate::runtime::Arena::new();
                let raw = arena.alloc_map();
                // SAFETY: the arena owns the map; these entries have i32 key/value types.
                unsafe {
                    (*raw).entries.borrow_mut().extend(
                        unrelated_duplicate_fixture(n)
                            .into_iter()
                            .map(|(key, value)| {
                                (
                                    key.to_le_bytes().to_vec(),
                                    crate::runtime::FieldKind::I32(value),
                                )
                            }),
                    );
                }
                // SAFETY: the arena outlives this exclusive mutator with matching types.
                let mut map: MapMut<'_, i32, i32> = unsafe {
                    MapMut::from_inner(
                        crate::internal::Private,
                        crate::runtime::InnerMapMut::new(raw, &arena),
                    )
                };
                if warm {
                    assert_eq!(map.get(2), Some(22));
                }
                assert!(map.remove(1));
                let actual = map.get(2);
                if actual != Some(22) {
                    failures.push((n, warm, actual));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "unrelated winners changed: {failures:?}"
        );
    }

    #[test]
    fn removed_key_does_not_reveal_a_shadowed_duplicate() {
        for n in [0, 11, 12, 13, 14, 64] {
            for warm in [false, true] {
                let mut map = Map::new();
                map.push_entry(1, 10);
                for i in 0..n {
                    map.push_entry(100 + i, i);
                }
                for (key, value) in [(1, 11), (2, 20), (1, 12)] {
                    map.push_entry(key, value);
                }
                if warm {
                    assert_eq!(map.get(&1), Some(&12));
                }
                let mut typed = map.clone();
                assert_eq!(map.remove(&1), Some(12));
                assert_eq!(map.remove(&1), None);
                assert!(typed.as_mut().remove(1));
                assert!(!typed.as_mut().remove(1));
                for map in [map, typed] {
                    assert_eq!(map.get(&1), None);
                    assert!(map.pairs().iter().all(|(key, _)| *key != 1));
                    assert_eq!(map.get(&2), Some(&20));
                    assert_eq!(map.len(), n as usize + 1);
                }
            }
        }
    }

    /// A map field of a message.
    #[cfg(all(pbrs_std, feature = "fixed-kernel"))]
    type MapField = crate::runtime::tests::Message;
    /// A map in an arena.
    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    struct MapField(crate::runtime::Arena, crate::runtime::RawMap);
    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    impl Default for MapField {
        fn default() -> Self {
            let arena = crate::runtime::Arena::new();
            let map = arena.alloc_map();
            Self(arena, map)
        }
    }
    #[cfg(all(pbrs_std, not(feature = "fixed-kernel")))]
    impl MapField {
        fn numbers(&mut self) -> MapMut<'_, i32, i32> {
            let inner = crate::runtime::InnerMapMut::new(self.1, &self.0);
            // SAFETY: the map has only these entries, and `self` is borrowed.
            unsafe { MapMut::from_inner(crate::internal::Private, inner) }
        }
    }

    #[cfg(pbrs_std)]
    #[test]
    fn edits_match_a_btree_model_across_backends() {
        use std::collections::BTreeMap;
        for (seed, keys) in [(1u64, 5), (2, 19), (3, 40), (4, 300), (5, 2000)] {
            let mut state = seed;
            let mut model = BTreeMap::new();
            let mut owned = Map::new();
            let mut typed = Map::new();
            let mut field = MapField::default();
            for step in 0..if cfg!(miri) { 200 } else { 4000 } {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let key = ((state >> 8) % keys) as i32 - 9;
                let mut raw_mut = field.numbers();
                match state % 32 {
                    0..=3 => {
                        model.insert(key, step);
                        owned.push_entry(key, step);
                        typed.push_entry(key, step);
                        raw_mut.insert(key, step);
                    }
                    4..=12 => {
                        let expected = model.remove(&key);
                        assert_eq!(owned.remove(&key), expected, "seed={seed} step={step}");
                        assert_eq!(typed.as_mut().remove(key), expected.is_some());
                        assert_eq!(raw_mut.remove(key), expected.is_some());
                    }
                    13..=30 => {
                        let fresh = model.insert(key, step).is_none();
                        assert_eq!(owned.insert(key, step), fresh);
                        assert_eq!(typed.as_mut().insert(key, step), fresh);
                        assert_eq!(raw_mut.insert(key, step), fresh);
                    }
                    _ if state >> 60 == 0 => {
                        model.clear();
                        owned.clear();
                        typed.as_mut().clear();
                        raw_mut.clear();
                    }
                    _ => {
                        let expected: Vec<_> = model.iter().map(|(k, v)| (*k, *v)).collect();
                        let mut seen: [Vec<(i32, i32)>; 3] = [
                            owned.iter().map(|(k, v)| (*k, *v)).collect(),
                            typed.as_view().iter().collect(),
                            raw_mut.as_view().iter().collect(),
                        ];
                        for seen in &mut seen {
                            seen.sort_unstable();
                            assert_eq!(*seen, expected, "seed={seed} step={step}");
                        }
                        assert_eq!(owned.len(), expected.len());
                        assert_eq!(typed.as_mut().len(), expected.len());
                        assert_eq!(raw_mut.len(), expected.len());
                    }
                }
                let expected = model.get(&key).copied();
                assert_eq!(owned.get(&key).copied(), expected);
                assert_eq!(typed.as_view().get(key), expected);
                assert_eq!(raw_mut.get(key), expected);
            }
        }
    }

    #[cfg(pbrs_std)]
    #[test]
    fn mutator_keys_and_values_yield_each_key_once() {
        let mut map = Map::new();
        for (key, value) in [("a", 1), ("b", 2), ("a", 3)] {
            map.push_entry(ProtoString::from(key), value);
        }
        let mutator = map.as_mut();
        let keys: Vec<_> = mutator.keys().map(|key| key.as_bytes().to_vec()).collect();
        assert_eq!(keys, [b"b", b"a"]);
        assert_eq!(mutator.values().collect::<Vec<_>>(), [2, 3]);

        let mut field = MapField::default();
        let mut raw = field.numbers();
        raw.insert(4, 40);
        assert_eq!(raw.keys().collect::<Vec<_>>(), [4]);
        assert_eq!(raw.values().collect::<Vec<_>>(), [40]);
    }

    #[test]
    fn large_edits_do_not_compare_every_key() {
        // Count comparisons rather than time: a scan needs about n * n / 2.
        #[derive(Clone)]
        struct Counted(u32, alloc::rc::Rc<core::cell::Cell<usize>>);
        impl PartialEq for Counted {
            fn eq(&self, other: &Self) -> bool {
                self.1.set(self.1.get() + 1);
                self.0 == other.0
            }
        }
        impl Eq for Counted {}
        impl PartialOrd for Counted {
            fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
                Some(self.cmp(other))
            }
        }
        impl Ord for Counted {
            fn cmp(&self, other: &Self) -> core::cmp::Ordering {
                self.0.cmp(&other.0)
            }
        }
        impl MapKey for Counted {
            const INDEXED: bool = true;
            fn hash_for_index<H: Hasher>(&self, state: &mut H) {
                self.0.hash(state);
            }
        }
        let n = if cfg!(miri) { 300 } else { 20_000 };
        let count = alloc::rc::Rc::new(core::cell::Cell::new(0));
        let key = |i| Counted(i, count.clone());
        let mut map = Map::new();
        for i in 0..n {
            assert!(map.insert(key(i), i));
        }
        for i in 0..n {
            assert_eq!(map.remove(&key(i)), Some(i));
        }
        assert!(map.is_empty());
        let comparisons = count.get();
        assert!(comparisons < n as usize * 20, "{comparisons} comparisons");
    }

    #[test]
    fn removal_preserves_cache_threshold_and_capacity_policy() {
        for n in [1, 4, 15, 16, 17, 64] {
            for warm in [false, true] {
                for through_mut in [false, true] {
                    let mut map = Map::new();
                    for i in 0..n {
                        map.push_entry(i, i);
                    }
                    if warm {
                        assert_eq!(map.get(&0), Some(&0));
                    }
                    let capacity = map.0.as_ref().map(|inner| inner.entries.capacity());
                    if through_mut {
                        assert!(map.as_mut().remove(0));
                    } else {
                        assert_eq!(map.remove(&0), Some(0));
                    }
                    if n == 1 && !through_mut {
                        assert!(map.0.is_none());
                    } else {
                        let inner = map.0.as_ref();
                        assert_eq!(inner.map(|inner| inner.entries.capacity()), capacity);
                        assert_eq!(
                            inner.is_some_and(|inner| inner.index.get().is_some()),
                            n > INDEX_THRESHOLD as i32
                        );
                    }
                    // Clear keeps typed entry capacity and drops its index; owned clear frees it.
                    if through_mut {
                        map.as_mut().clear();
                        assert_eq!(
                            map.0.as_ref().map(|inner| inner.entries.capacity()),
                            capacity
                        );
                        assert!(
                            map.0
                                .as_ref()
                                .is_some_and(|inner| inner.index.get().is_none())
                        );
                    } else {
                        map.clear();
                        assert!(map.0.is_none());
                    }
                }
            }
        }
    }

    #[cfg(not(feature = "fixed-kernel"))]
    #[test]
    fn raw_removal_releases_only_removed_bytes_and_keeps_survivors_live() {
        let arena = crate::runtime::Arena::new();
        let raw = arena.alloc_map();
        // SAFETY: the arena owns both matching raw key/value storage and each retained value.
        unsafe {
            for (key, value) in [(2i32, 20u8), (1, 10), (2, 21), (2, 22)] {
                let pointer = crate::runtime::retain_bytes(&(*raw).strs, vec![value; 96]);
                (*raw).entries.borrow_mut().push((
                    key.to_le_bytes().to_vec(),
                    crate::runtime::FieldKind::Bytes(pointer),
                ));
            }
        }
        // SAFETY: this exclusive mutator has matching i32/ProtoBytes entries in a live arena.
        let mut map: MapMut<'_, i32, crate::string::ProtoBytes> = unsafe {
            MapMut::from_inner(
                crate::internal::Private,
                crate::runtime::InnerMapMut::new(raw, &arena),
            )
        };
        assert!(map.remove(1));
        assert_eq!(map.get(2).map(|value| value.to_vec()), Some(vec![22; 96]));
        // SAFETY: storage is inspected without mutation while the arena and mutator are live.
        assert_eq!(unsafe { (*raw).strs.borrow().len() }, 3);
        assert!(map.remove(2));
        assert_eq!(map.get(2), None);
        assert!(!map.remove(2));
        // SAFETY: no retained entry remains; each removed allocation was released once.
        assert!(unsafe { (*raw).strs.borrow().is_empty() });
        assert!(map.insert(3, crate::string::ProtoBytes::from(vec![7; 128])));
        assert_eq!(map.get(3).map(<[u8]>::len), Some(128));
        map.clear();
        // SAFETY: clear has released all raw bytes storage while the arena remains live.
        assert!(unsafe { (*raw).strs.borrow().is_empty() });
    }

    #[derive(Debug, Default)]
    struct KeyFaults {
        hash: core::cell::Cell<bool>,
        eq: core::cell::Cell<bool>,
        drop_key: core::cell::Cell<Option<i32>>,
        clones: core::cell::Cell<usize>,
    }
    #[derive(Debug)]
    struct FaultKey(i32, alloc::rc::Rc<KeyFaults>);
    impl Clone for FaultKey {
        fn clone(&self) -> Self {
            self.1.clones.set(self.1.clones.get() + 1);
            Self(self.0, self.1.clone())
        }
    }
    impl PartialEq for FaultKey {
        fn eq(&self, other: &Self) -> bool {
            assert!(!self.1.eq.replace(false), "armed Eq panic");
            self.0 == other.0
        }
    }
    impl Eq for FaultKey {}
    impl PartialOrd for FaultKey {
        fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }
    impl Ord for FaultKey {
        fn cmp(&self, other: &Self) -> core::cmp::Ordering {
            self.0.cmp(&other.0)
        }
    }
    impl Drop for FaultKey {
        fn drop(&mut self) {
            let armed = self.1.drop_key.get() == Some(self.0);
            if armed {
                self.1.drop_key.set(None);
            }
            assert!(!armed, "armed key Drop panic");
        }
    }
    impl MapKey for FaultKey {
        const INDEXED: bool = true;
        fn hash_for_index<H: Hasher>(&self, state: &mut H) {
            assert!(!self.1.hash.replace(false), "armed Hash panic");
            self.0.hash(state);
        }
    }
    impl MapQuery<FaultKey> for &FaultKey {
        fn eq_key(&self, key: &FaultKey) -> bool {
            *self == key
        }
        fn to_owned_key(&self) -> FaultKey {
            (*self).clone()
        }
        fn key_bytes(&self) -> Vec<u8> {
            self.0.to_le_bytes().to_vec()
        }
    }
    #[derive(Debug, Default)]
    struct ValueFaults {
        drops: core::cell::RefCell<Vec<i32>>,
        drop_value: core::cell::Cell<Option<i32>>,
    }
    #[derive(Clone, Debug)]
    struct FaultValue(i32, alloc::rc::Rc<ValueFaults>);
    impl Drop for FaultValue {
        fn drop(&mut self) {
            self.1.drops.borrow_mut().push(self.0);
            let armed = self.1.drop_value.get() == Some(self.0);
            if armed {
                self.1.drop_value.set(None);
            }
            assert!(!armed, "armed value Drop panic");
        }
    }
    fn fault_map(
        duplicate: bool,
    ) -> (
        Map<FaultKey, FaultValue>,
        alloc::rc::Rc<KeyFaults>,
        alloc::rc::Rc<ValueFaults>,
    ) {
        let keys = alloc::rc::Rc::new(KeyFaults::default());
        let values = alloc::rc::Rc::new(ValueFaults::default());
        let mut map = Map::new();
        for id in 0..20 {
            map.push_entry(FaultKey(id, keys.clone()), FaultValue(id, values.clone()));
        }
        if duplicate {
            map.push_entry(FaultKey(1, keys.clone()), FaultValue(20, values.clone()));
        }
        assert_eq!(map.len(), 20); // Warm the index with all fault flags disabled.
        (map, keys, values)
    }
    fn assert_value_drops_once(values: &ValueFaults, n: i32) {
        let mut drops = values.drops.borrow().clone();
        drops.sort_unstable();
        assert_eq!(drops, (0..n).collect::<Vec<_>>());
    }

    #[test]
    fn removal_panic_guards_prevent_stale_visible_indexes() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        // Hash and Eq run during lookup, before mutation; the cache stays valid.
        for fault in [false, true] {
            let (mut map, keys, values) = fault_map(false);
            let query = FaultKey(1, keys.clone());
            if fault { &keys.hash } else { &keys.eq }.set(true);
            assert!(catch_unwind(AssertUnwindSafe(|| map.remove(&query))).is_err());
            assert_eq!(map.pairs().len(), 20);
            assert!(
                map.0
                    .as_ref()
                    .is_some_and(|inner| inner.index.get().is_some())
            );
            assert!(values.drops.borrow().is_empty());
            assert_eq!(map.get(&query).map(|value| value.0), Some(1));
            drop(map);
            assert_value_drops_once(&values, 20);
        }

        for duplicate in [false, true] {
            let (mut map, keys, values) = fault_map(duplicate);
            let query = FaultKey(1, keys.clone());
            keys.drop_key.set(Some(1));
            assert!(catch_unwind(AssertUnwindSafe(|| map.remove(&query))).is_err());
            // A shadowed entry is dropped before the visible one is removed,
            // so its panic leaves the visible value and no cache.
            assert_eq!(map.pairs().len(), if duplicate { 20 } else { 19 });
            assert_eq!(
                map.0
                    .as_ref()
                    .is_some_and(|inner| inner.index.get().is_some()),
                !duplicate
            );
            assert_eq!(*values.drops.borrow(), [1]);
            assert_eq!(
                map.get(&query).map(|value| value.0),
                duplicate.then_some(20)
            );
            assert_eq!(
                map.get(&FaultKey(2, keys.clone())).map(|value| value.0),
                Some(2)
            );
            drop(map);
            assert_value_drops_once(&values, if duplicate { 21 } else { 20 });
        }

        // A typed mutator drops its removed value after cache repair.
        let (mut map, keys, values) = fault_map(false);
        let query = FaultKey(1, keys.clone());
        values.drop_value.set(Some(1));
        assert!(catch_unwind(AssertUnwindSafe(|| map.as_mut().remove(&query))).is_err());
        assert_eq!(map.pairs().len(), 19);
        assert!(
            map.0
                .as_ref()
                .is_some_and(|inner| inner.index.get().is_some())
        );
        assert_eq!(*values.drops.borrow(), [1]);
        assert_eq!(map.get(&query).map(|value| value.0), None);
        drop(map);
        assert_value_drops_once(&values, 20);
    }

    #[test]
    fn warm_removal_reuses_index_without_key_clones() {
        let (mut map, keys, values) = fault_map(false);
        keys.clones.set(0);
        let before = map
            .0
            .as_ref()
            .and_then(|inner| inner.index.get())
            .map(|index| index.slots.as_ptr());
        let removed = map.remove(&FaultKey(7, keys.clone()));
        assert_eq!(removed.as_ref().map(|value| value.0), Some(7));
        assert_eq!(
            map.0
                .as_ref()
                .and_then(|inner| inner.index.get())
                .map(|index| index.slots.as_ptr()),
            before
        );
        for key in 0..20 {
            assert_eq!(
                map.get(&FaultKey(key, keys.clone())).map(|value| value.0),
                (key != 7).then_some(key)
            );
        }
        assert_eq!(keys.clones.get(), 0);
        drop(removed);
        drop(map);
        assert_value_drops_once(&values, 20);
    }

    #[test]
    fn empty_eq_and_zeroed() {
        let z: Map<i32, i32> = unsafe { core::mem::zeroed() };
        assert!(z.is_empty());
        assert_eq!(z, Map::new());
        assert_eq!(
            core::mem::size_of::<Map<i32, i32>>(),
            core::mem::size_of::<usize>()
        );
        drop(z);
    }

    #[test]
    fn equality_matches_hash_map_last_wins() {
        use std::collections::HashMap;
        // Include both sides of the lazy-index boundary and maps with the
        // same logical entries but different wire order and shadowed values.
        for n in [0, 1, 2, 8, 15, 16, 17, 64, 256] {
            if cfg!(miri) && n > 17 {
                continue;
            }
            for distinct in [1, 3, n.max(1)] {
                let mut left = Map::new();
                let mut expected = HashMap::new();
                for i in 0..n {
                    let key = (i * 17 + 3) % distinct;
                    left.push_entry(key, i);
                    expected.insert(key, i);
                }
                let mut right = Map::new();
                for (&key, &value) in &expected {
                    right.push_entry(key, -1);
                    right.push_entry(key, value);
                }
                assert_eq!(left, right, "n={n}, distinct={distinct}");
                assert_eq!(right, left, "n={n}, distinct={distinct}");
                for changed_key in [0, 3, 17, 257] {
                    for changed_value in [-2, 0, 1, 17, 257] {
                        let mut changed = right.clone();
                        let mut expected_changed = expected.clone();
                        changed.insert(changed_key, changed_value);
                        expected_changed.insert(changed_key, changed_value);
                        assert_eq!(
                            left == changed,
                            expected == expected_changed,
                            "n={n}, distinct={distinct}, key={changed_key}, value={changed_value}"
                        );
                        assert_eq!(changed == left, expected_changed == expected);
                    }
                }
                for missing in expected.keys() {
                    let mut changed = Map::new();
                    let mut expected_changed = expected.clone();
                    expected_changed.remove(missing);
                    // Keep cardinality unchanged while replacing one key.
                    expected_changed.insert(1000, -1);
                    for (&key, &value) in &expected_changed {
                        changed.push_entry(key, value);
                    }
                    assert_eq!(left == changed, expected == expected_changed);
                    assert_eq!(changed == left, expected_changed == expected);
                }
            }
        }
    }

    #[test]
    fn equality_retains_non_reflexive_value_semantics() {
        let mut left = Map::new();
        left.push_entry(1, f64::NAN);
        let right = left.clone();
        assert_ne!(left, right);
        left.insert(1, -0.0);
        let mut right = Map::new();
        right.push_entry(1, 0.0);
        assert_eq!(left, right);
    }

    #[test]
    fn equality_compares_string_keys_as_raw_bytes() {
        for n in [2, 16, 32] {
            let mut left = Map::new();
            let mut right = Map::new();
            let mut expected_left = std::collections::HashMap::new();
            let mut expected_right = std::collections::HashMap::new();
            for i in 0..n {
                let key = vec![0xff, i, 0x80];
                left.push_entry(ProtoString::from_bytes(&key), i);
                expected_left.insert(key, i);
            }
            for i in (0..n).rev() {
                let key = vec![0xff, i, 0x80];
                right.push_entry(ProtoString::from_bytes(&key), 0);
                right.push_entry(ProtoString::from_bytes(&key), i);
                expected_right.insert(key, i);
            }
            assert_eq!(left == right, expected_left == expected_right);
            assert_eq!(right, left);
            let replacement = vec![0xff, 0, 0x81];
            right.remove(&ProtoString::from_bytes(&[0xff, 0, 0x80]));
            right.push_entry(ProtoString::from_bytes(&replacement), 0);
            expected_right.remove(&vec![0xff, 0, 0x80]);
            expected_right.insert(replacement, 0);
            assert_eq!(left == right, expected_left == expected_right);
            assert_ne!(right, left);
        }
    }

    #[test]
    fn equality_preserves_value_comparison_direction() {
        // Even a user type with an asymmetric comparison is called in the
        // existing direction: the looked-up right value compares to the left.
        #[derive(Clone, Debug)]
        struct Directional(u8);
        impl PartialEq for Directional {
            fn eq(&self, other: &Self) -> bool {
                self.0 <= other.0
            }
        }
        let mut left = Map::new();
        let mut right = Map::new();
        for n in [1, 16, 32] {
            left.clear();
            right.clear();
            for key in 0..n {
                left.push_entry(key, Directional(1));
                right.push_entry(key, Directional(2));
            }
            assert_ne!(left, right);
            assert_eq!(right, left);
        }
    }

    #[test]
    fn equality_observes_warm_index_mutations() {
        let mut left = Map::new();
        let mut right = Map::new();
        for key in 0..32 {
            left.push_entry(key, key * 10);
        }
        for key in (0..32).rev() {
            right.push_entry(key, key * 10);
        }
        assert_eq!(left, right); // Builds both indexes.
        assert!(!left.insert(17, -1));
        assert_ne!(left, right);
        assert!(!right.as_mut().insert(17, -1));
        assert_eq!(left, right);
        assert!(left.insert(33, 330));
        assert_ne!(left, right);
        assert!(right.as_mut().insert(33, 330));
        assert_eq!(left, right);
        left.push_entry(17, 170); // Drops one index, keeps a shadowed entry.
        assert_ne!(left, right);
        assert!(!right.insert(17, 170));
        assert_eq!(left, right);
        assert_eq!(left.remove(&17), Some(170));
        assert_ne!(left, right);
        assert_eq!(right.remove(&17), Some(170));
        assert_eq!(left, right);
        assert!(left.as_mut().remove(33));
        assert_ne!(left, right);
        assert_eq!(right.remove(&33), Some(330));
        assert_eq!(left, right);
    }

    #[test]
    fn insert_remove() {
        let mut m = Map::new();
        assert!(m.insert(1, 2));
        assert!(!m.insert(1, 3));
        assert_eq!(m.get(&1), Some(&3));
        assert_eq!(m.remove(&1), Some(3)); // Map::remove still returns Option
        assert!(m.is_empty());
    }

    #[test]
    fn push_entry_last_wins_and_pairs_keep_wire_order() {
        let mut m = Map::new();
        m.push_entry(1, 10);
        m.push_entry(2, 20);
        m.push_entry(1, 11);
        assert_eq!(m.pairs().len(), 3);
        assert_eq!(m.len(), 2);
        assert_eq!(m.get(&1), Some(&11));
        assert_eq!(m.get(&2), Some(&20));
        assert_eq!(m.as_view().get(1), Some(11));
        assert_eq!(m.as_view().len(), 2);
        let mut it = m.iter();
        assert_eq!(it.next(), Some((&2, &20)));
        assert_eq!(it.next(), Some((&1, &11)));
        assert_eq!(it.next(), None);
    }

    #[test]
    fn index_invalidates_on_insert_remove_clear_push() {
        let mut m = Map::new();
        m.push_entry(1, 1);
        m.push_entry(2, 2);
        assert_eq!(m.get(&1), Some(&1));
        m.push_entry(1, 9);
        assert_eq!(m.get(&1), Some(&9));
        assert_eq!(m.len(), 2);
        assert!(!m.insert(2, 8));
        assert_eq!(m.get(&2), Some(&8));
        assert_eq!(m.remove(&1), Some(9));
        assert_eq!(m.get(&1), None);
        assert_eq!(m.len(), 1);
        m.clear();
        assert!(m.is_empty());
        assert_eq!(m.get(&2), None);
        assert_eq!(m.len(), 0);
    }

    #[test]
    fn map_mut_uses_index_and_from_slice_still_scans() {
        let mut m = Map::new();
        m.push_entry(1, 1);
        m.push_entry(1, 2);
        {
            let mut mm = m.as_mut();
            assert_eq!(mm.len(), 1);
            assert_eq!(mm.get(1), Some(2));
            assert!(mm.remove(1));
            assert!(mm.is_empty());
        }
        let pairs = [(3, 30), (3, 31)];
        let view = MapView::from_slice(&pairs);
        assert_eq!(view.get(3), Some(31));
        assert_eq!(view.len(), 1);
    }

    #[cfg(not(feature = "fixed-kernel"))]
    #[test]
    fn arena_backed_map_iteration_does_not_leak_key_bytes() {
        let arena = crate::runtime::Arena::new();
        let raw = arena.alloc_map();
        // SAFETY: `raw` points to a map owned by `arena`; no view exists while inserting.
        unsafe {
            (*raw)
                .entries
                .borrow_mut()
                .push((b"alpha".to_vec(), crate::runtime::FieldKind::I32(7)));
        }
        // SAFETY: `arena` owns the map throughout the lifetime of this immutable view.
        let view: MapView<'_, ProtoString, i32> = unsafe { MapView::from_raw_ptr(raw) };
        let pairs: Vec<_> = view
            .iter()
            .map(|(key, value)| (key.as_bytes().to_vec(), value))
            .collect();
        assert_eq!(pairs, vec![(b"alpha".to_vec(), 7)]);
    }

    fn oracle_last_wins(wire: &[(i32, i32)]) -> (usize, Vec<(i32, i32)>) {
        use std::collections::HashMap;
        let mut last: HashMap<i32, i32> = HashMap::new();
        for (k, v) in wire {
            last.insert(*k, *v);
        }
        let mut order = Vec::new();
        for (i, (k, _)) in wire.iter().enumerate() {
            if wire[i + 1..].iter().all(|(k2, _)| k2 != k) {
                order.push((*k, last[k]));
            }
        }
        (last.len(), order)
    }

    #[test]
    fn hybrid_matches_scan_across_threshold() {
        // White-box boundary: below INDEX_THRESHOLD reads scan, at and above
        // they use the sorted index. Semantics must be identical.
        for n in [
            0,
            1,
            2,
            INDEX_THRESHOLD - 1,
            INDEX_THRESHOLD,
            INDEX_THRESHOLD + 1,
            64,
            100,
        ] {
            let wire: Vec<(i32, i32)> = (0..n as i32)
                .map(|i| ((i * 7 + 3) % ((n / 2 + 1) as i32).max(1), i))
                .collect();
            let mut m = Map::new();
            for (k, v) in &wire {
                m.push_entry(*k, *v);
            }
            let (unique, order) = oracle_last_wins(&wire);
            // Growth may drop shadowed entries but never visible ones.
            assert_eq!(
                oracle_last_wins(m.pairs()).1,
                order,
                "pairs keep wire order (n={n})"
            );
            assert_eq!(m.len(), unique, "len (n={n})");
            assert_eq!(m.as_view().len(), unique, "view len (n={n})");
            for (k, v) in &order {
                assert_eq!(m.get(k), Some(v), "get {k} (n={n})");
                assert_eq!(m.as_view().get(*k), Some(*v), "view get {k} (n={n})");
            }
            assert_eq!(m.get(&i32::MIN), None, "missing key (n={n})");
            let got: Vec<(i32, i32)> = m.iter().map(|(k, v)| (*k, *v)).collect();
            assert_eq!(got, order, "iter order (n={n})");
            let vgot: Vec<(i32, i32)> = m.as_view().iter().collect();
            assert_eq!(vgot, order, "view iter order (n={n})");
        }
    }

    #[test]
    fn hybrid_hot_index_survives_insert_and_rebuilds_after_remove() {
        let n = INDEX_THRESHOLD + 8;
        let mut m = Map::new();
        for i in 0..n as i32 {
            m.push_entry(i, i * 10);
        }
        // Build the index, then mutate through both owned and view APIs.
        assert_eq!(m.get(&0), Some(&0));
        assert!(!m.insert(0, 1));
        assert!(m.insert(n as i32, -1));
        assert_eq!(m.get(&0), Some(&1));
        assert_eq!(m.get(&(n as i32)), Some(&-1));
        assert_eq!(m.len(), n + 1);
        {
            let mut mm = m.as_mut();
            assert!(!mm.insert(1, 11));
            assert!(mm.insert(n as i32 + 1, -2));
            assert_eq!(mm.get(1), Some(11));
            assert_eq!(mm.len(), n + 2);
            assert!(mm.remove(1));
            assert_eq!(mm.get(1), None);
            assert_eq!(mm.len(), n + 1);
        }
        m.push_entry(1000, 50);
        m.push_entry(1000, 51);
        assert_eq!(m.get(&1000), Some(&51));
        assert_eq!(m.remove(&1000), Some(51));
        assert_eq!(m.get(&1000), None);
        let (unique, order) = oracle_last_wins(m.pairs());
        assert_eq!(m.len(), unique);
        let got: Vec<(i32, i32)> = m.iter().map(|(k, v)| (*k, *v)).collect();
        assert_eq!(got, order);
    }

    #[cfg(not(feature = "fixed-kernel"))]
    #[test]
    fn arena_backed_map_values_are_reclaimed() {
        let arena = crate::runtime::Arena::new();
        let raw = arena.alloc_map();
        // SAFETY: raw is owned by arena and exclusively borrowed by map until
        // map is dropped before its backing arena.
        let mut map: MapMut<'_, ProtoString, ProtoString> = unsafe { MapMut::from_raw_inner(raw) };
        assert!(map.insert("alpha", "one"));
        assert!(!map.insert("alpha", "two"));
        assert_eq!(
            map.get("alpha").map(|v| v.as_bytes()),
            Some(b"two".as_slice())
        );
        assert!(map.remove("alpha"));
        assert!(map.is_empty());
    }
}
