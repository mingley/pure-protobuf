//! Maps, behind `MapView` and `MapMut`.
//!
//! A map is a list of entries in the order of the wire, and the last entry of a
//! key is the valid one. A lookup goes through the list from the end. An index
//! for large maps belongs here, and nothing outside this file would change.
//!
//! An entry whose value is not in its closed enum is an unknown field of the
//! message. It stays in the list, which is how it is written again, and is
//! hidden from every reader.
//!
//! # Safety
//!
//! As for [`array`](super::array): a raw map is a field of a live message, with
//! keys `K` and values `V`. A mutator has the only access and passes its arena.

use super::collection::{KernelCodec, read, store, text};
use super::message::Arena;
use crate::kernel::block::Header;
use crate::kernel::copy;
use crate::kernel::node::{self, List, Node, Slot, Str, UNKNOWN, at, has};
use crate::kernel::table::{Kind, Table};
use crate::map::{MapKey, MapValue};
use crate::proxied::{Mut, MutProxied, Proxied, View};
use std::any::Any;
use std::collections::HashSet;

/// Up to this many entries, comparing keys is faster than hashing them.
const SMALL: usize = 8;

/// A map field and the table of its entries.
#[derive(Clone, Copy)]
pub struct RawMap {
    list: *mut List,
    entry: &'static Table,
}
impl std::fmt::Debug for RawMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.list.fmt(f)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct InnerMapMut<'msg> {
    pub(crate) raw: RawMap,
    pub(crate) arena: &'msg Arena,
}
impl<'msg> InnerMapMut<'msg> {
    #[inline(always)]
    pub fn new(raw: RawMap, arena: &'msg Arena) -> Self {
        Self { raw, arena }
    }
}

pub fn empty_map<K: MapKey, V: MapValue>() -> crate::map::MapView<'static, K, V> {
    crate::map::MapView::from_slice(&[])
}

/// A key of any type. Numbers are extended with zeroes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Key<'a> {
    Number(u64),
    Text(&'a [u8]),
}
impl<'a> Key<'a> {
    /// `bytes` are those of a string, or of a number from its low end.
    fn new(bytes: &'a [u8], entry: &Table) -> Self {
        if matches!(entry.fields[0].kind, Kind::Str | Kind::Bytes) {
            return Key::Text(bytes);
        }
        let mut number = [0; 8];
        for (to, &from) in number.iter_mut().zip(bytes) {
            *to = from;
        }
        Key::Number(u64::from_le_bytes(number))
    }
}

/// Zeroes: the value of any number, enum or string pointer that is not set.
#[repr(align(8))]
struct Zero([u8; 16]);
static ZERO: Zero = Zero([0; 16]);

/// The entries of a map.
#[derive(Clone, Copy)]
pub(super) struct Entries<'a> {
    nodes: &'a [*mut Node],
    entry: &'static Table,
}
impl<'a> Entries<'a> {
    /// # Safety
    /// `list` holds entries that live, and do not change, for `'a`.
    pub(super) unsafe fn new(list: List, entry: &'static Table) -> Self {
        Entries {
            // SAFETY: by the contract.
            nodes: unsafe { list.as_slice() },
            entry,
        }
    }
    pub(super) fn key(self, m: *const Node) -> Key<'a> {
        let field = &self.entry.fields[0];
        // SAFETY: `m` is an entry, and `new` got the kind of its key.
        unsafe {
            let set = has(m, 0);
            match field.kind {
                Kind::Str | Kind::Bytes if !set => Key::Text(&[]),
                Kind::Str | Kind::Bytes => Key::Text((*at::<Str>(m, field.offset)).as_slice()),
                _ if !set => Key::Number(0),
                Kind::Bool => Key::Number(u64::from(*at::<bool>(m, field.offset))),
                kind if kind.width() == 4 => Key::Number(u64::from(*at::<u32>(m, field.offset))),
                _ => Key::Number(*at(m, field.offset)),
            }
        }
    }
    /// The place of the value. Null when it is not set.
    pub(super) fn value(self, m: *const Node) -> *const u8 {
        // SAFETY: `m` is an entry.
        unsafe {
            if has(m, 1) {
                at::<u8>(m, self.entry.fields[1].offset)
            } else {
                std::ptr::null()
            }
        }
    }
    /// Whether the entry counts as an unknown field.
    #[inline(always)]
    fn hidden(self, m: *const Node) -> bool {
        // SAFETY: `m` is an entry.
        unsafe {
            matches!(self.entry.fields[1].kind, Kind::Enum) && !has(m, 1) && (*m).has & UNKNOWN != 0
        }
    }
    fn find(self, key: Key<'_>) -> Option<usize> {
        let same = |&m: &*mut Node| self.key(m) == key && !self.hidden(m);
        self.nodes.iter().rposition(same)
    }
    pub(super) fn lookup(self, key: Key<'_>) -> Option<*mut Node> {
        self.find(key).map(|i| self.nodes[i])
    }
    /// The valid entry of each key, in the order of the wire.
    pub(super) fn valid(self) -> Vec<*mut Node> {
        let mut valid: Vec<*mut Node> = Vec::with_capacity(self.nodes.len());
        if self.nodes.len() <= SMALL {
            for (i, &m) in self.nodes.iter().enumerate() {
                let key = self.key(m);
                let mut later = self.nodes[i + 1..].iter();
                if !self.hidden(m) && later.all(|&m| self.key(m) != key || self.hidden(m)) {
                    valid.push(m);
                }
            }
            return valid;
        }
        let mut seen = HashSet::with_capacity(self.nodes.len());
        let nodes = self.nodes.iter().rev().copied();
        valid.extend(nodes.filter(|&m| !self.hidden(m) && seen.insert(self.key(m))));
        valid.reverse();
        valid
    }
    pub(super) fn len(self) -> usize {
        match self.nodes.len() {
            0 => 0,
            _ => self.valid().len(),
        }
    }
}

#[inline]
unsafe fn entries<'a>(raw: RawMap) -> Entries<'a> {
    // SAFETY: see the module.
    unsafe { Entries::new(*raw.list, raw.entry) }
}

impl RawMap {
    #[inline(always)]
    pub(super) fn new(list: *mut List, entry: &'static Table) -> Self {
        RawMap { list, entry }
    }
}

/// The view of an entry's value.
unsafe fn value_view<'msg, V: Proxied + 'static>(
    entries: Entries<'_>,
    m: *const Node,
    codec: Option<KernelCodec<'_, V>>,
) -> Option<View<'msg, V>> {
    const EMPTY: &Str = &Str::EMPTY;
    let mut place = entries.value(m);
    // SAFETY: see the module. A value that is not set reads as zero, as an empty
    // string or as an empty message.
    unsafe {
        let unset = node::unset();
        if place.is_null() {
            place = match entries.entry.fields[1].kind {
                Kind::Str | Kind::Bytes => std::ptr::from_ref(EMPTY).cast(),
                Kind::Msg | Kind::Group => (&raw const unset).cast(),
                _ => ZERO.0.as_ptr(),
            };
        }
        read::<V>(place, codec)
    }
}

pub(crate) fn kernel_map_len(raw: RawMap) -> usize {
    // SAFETY: see the module.
    unsafe { entries(raw) }.len()
}

#[inline]
pub(crate) unsafe fn kernel_map_get_bytes<'msg, V: Proxied + 'static>(
    raw: RawMap,
    key: &[u8],
    codec: Option<KernelCodec<'_, V>>,
) -> Option<View<'msg, V>> {
    // SAFETY: see the module.
    unsafe {
        let entries = entries(raw);
        let m = entries.lookup(Key::new(key, raw.entry))?;
        value_view::<V>(entries, m, codec)
    }
}

/// The valid entries as views, in the order of the wire.
pub(crate) unsafe fn kernel_map_views<'msg, K, V>(
    raw: RawMap,
    codec: Option<KernelCodec<'_, V>>,
) -> Vec<(View<'msg, K>, View<'msg, V>)>
where
    K: Proxied + 'static,
    V: Proxied + 'static,
{
    // SAFETY: see the module. A key has the type of its field.
    unsafe {
        let entries = entries(raw);
        let view = |m: *mut Node| {
            let offset = entries.entry.fields[0].offset;
            let key = match entries.key(m) {
                Key::Text(text) => super::bytes_to_view::<K>(text).unwrap_unchecked(),
                _ if has(m, 0) => read::<K>(at::<u8>(m, offset), None)?,
                _ => read::<K>(ZERO.0.as_ptr(), None)?,
            };
            Some((key, value_view::<V>(entries, m, codec)?))
        };
        entries.valid().into_iter().filter_map(view).collect()
    }
}

pub(crate) unsafe fn kernel_map_get_mut<'msg, V: MutProxied + 'static>(
    raw: RawMap,
    key: &[u8],
    arena: &'msg Arena,
    codec: Option<KernelCodec<'_, V>>,
) -> Option<Mut<'msg, V>> {
    let h = arena.header();
    // SAFETY: see the module. The entry forgets its input like any parent.
    unsafe {
        let codec = codec?;
        let m = entries(raw).lookup(Key::new(key, raw.entry))?;
        let slot = Slot::of(raw.entry, 1);
        codec.edit(node::child_mut(h, m, slot, codec.table()?), h)
    }
}

/// Writes the key and the value of a new entry.
unsafe fn fill<K: 'static, V: 'static>(
    h: *mut Header,
    m: *mut Node,
    entry: &'static Table,
    key: K,
    value: V,
    codec: Option<KernelCodec<'_, V>>,
) {
    // SAFETY: see the module.
    unsafe {
        store(key, at(m, entry.fields[0].offset), h, None);
        store(value, at(m, entry.fields[1].offset), h, codec);
        (*m).has = 3;
    }
}

/// True when the key is new.
pub(crate) unsafe fn kernel_map_insert<K: 'static, V: 'static>(
    raw: RawMap,
    key: K,
    value: V,
    arena: &Arena,
    codec: Option<KernelCodec<'_, V>>,
) -> bool {
    let h = arena.header();
    // SAFETY: see the module.
    unsafe {
        let mut number = [0; 8];
        let found = {
            let key = match text(&key) {
                Some(text) => Key::Text(text),
                None => {
                    number_bytes(&key, &mut number);
                    Key::Number(u64::from_le_bytes(number))
                }
            };
            entries(raw).find(key)
        };
        let Some(i) = found else {
            let m = node::new_node(h, raw.entry);
            fill(h, m, raw.entry, key, value, codec);
            node::push::<*mut Node>(h, raw.list).write(m);
            return true;
        };
        let m = entries(raw).nodes[i];
        let slot = Slot::of(raw.entry, 1);
        match text(&value) {
            Some(bytes) => node::set_bytes(h, m, slot, bytes),
            None => {
                node::clear(h, m, 1, raw.entry);
                store(value, at(m, slot.offset), h, codec);
                (*m).has |= 2;
            }
        }
        false
    }
}
/// The bytes of a number, from its low end.
fn number_bytes<K: 'static>(key: &K, to: &mut [u8; 8]) {
    let key: &dyn Any = key;
    if let Some(&key) = key.downcast_ref::<i32>() {
        to[..4].copy_from_slice(&key.to_le_bytes());
    } else if let Some(&key) = key.downcast_ref::<u32>() {
        to[..4].copy_from_slice(&key.to_le_bytes());
    } else if let Some(&key) = key.downcast_ref::<i64>() {
        *to = key.to_le_bytes();
    } else if let Some(&key) = key.downcast_ref::<u64>() {
        *to = key.to_le_bytes();
    } else if let Some(&key) = key.downcast_ref::<bool>() {
        to[0] = u8::from(key);
    }
}

/// Removes all entries that `goes` selects, and returns whether there was one.
unsafe fn remove_if(
    raw: RawMap,
    arena: &Arena,
    goes: impl Fn(Entries<'_>, *mut Node) -> bool,
) -> bool {
    // SAFETY: see the module. The entries are only looked at one by one, since
    // the list changes meanwhile.
    unsafe {
        let one = Entries::new(List::EMPTY, raw.entry);
        let len = (*raw.list).len as usize;
        let mut kept = 0;
        for i in 0..len {
            let place = (*raw.list).ptr.cast::<*mut Node>();
            let m = *place.add(i);
            if !one.hidden(m) && goes(one, m) {
                Header::waste(arena.header(), copy::usage(m, raw.entry).owned);
            } else {
                *place.add(kept) = m;
                kept += 1;
            }
        }
        (*raw.list).len = kept as u32;
        kept != len
    }
}
pub(crate) unsafe fn kernel_map_remove(raw: RawMap, key: &[u8], arena: &Arena) -> bool {
    let key = Key::new(key, raw.entry);
    // SAFETY: see the module.
    unsafe { remove_if(raw, arena, |entries, m| entries.key(m) == key) }
}
pub(crate) unsafe fn kernel_map_clear(raw: RawMap, arena: &Arena) {
    // SAFETY: see the module.
    unsafe { remove_if(raw, arena, |_, _| true) };
}

/// A list of entries for keys that differ.
pub(super) unsafe fn new_map<K: 'static, V: 'static>(
    h: *mut Header,
    entry: &'static Table,
    pairs: Vec<(K, V)>,
    codec: Option<KernelCodec<'_, V>>,
) -> List {
    let mut list = List::EMPTY;
    // SAFETY: see the module.
    unsafe {
        if !pairs.is_empty() {
            node::reserve(h, &mut list, pairs.len(), size_of::<*mut Node>());
        }
        for (key, value) in pairs {
            let m = node::new_node(h, entry);
            fill(h, m, entry, key, value, codec);
            node::push::<*mut Node>(h, &mut list).write(m);
        }
    }
    list
}
