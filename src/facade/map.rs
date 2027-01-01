//! Maps, behind `MapView` and `MapMut`.
//!
//! The kernel stores keys and values by their size: see [`map`](crate::kernel::map).
//! `stored!` finds these types for the Rust types of a map.
//!
//! # Safety
//!
//! As for [`array`](super::array): a raw map is a field of a live message, with
//! keys `K` and values `V`. A mutator has the only access and passes its arena.

use super::collection::{KernelCodec, buffer, is_text, read, store, text};
use super::message::Arena;
use crate::kernel::block::Header;
use crate::kernel::map::{self, Entries, Key};
use crate::kernel::node::{self, List, Node, Str};
use crate::kernel::table::Field;
use crate::map::{MapKey, MapValue};
use crate::proxied::{Mut, MutProxied, Proxied, View};
use std::marker::PhantomData;
use std::mem::{MaybeUninit, transmute_copy};

/// A map and its field.
#[derive(Clone, Copy)]
pub struct RawMap {
    list: *mut List,
    field: &'static Field,
}
impl RawMap {
    #[inline(always)]
    pub(super) fn new(list: *mut List, field: &'static Field) -> Self {
        RawMap { list, field }
    }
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

/// Runs `$e` with `$A` and `$B` as the stored types of a key and a value.
macro_rules! stored {
    ($K:ty => $A:ident, $V:ty, $codec:expr => $B:ident, $e:expr) => {
        stored!($K => $A, if $codec.is_some_and(|c| c.table().is_some()) {
            type $B = *mut Node;
            $e
        } else {
            stored!($V => $B, $e)
        })
    };
    ($T:ty => $A:ident, $e:expr) => {
        if is_text::<$T>() {
            type $A = Str;
            $e
        } else {
            match size_of::<$T>() {
                1 => {
                    type $A = u8;
                    $e
                }
                4 => {
                    type $A = u32;
                    $e
                }
                _ => {
                    type $A = u64;
                    $e
                }
            }
        }
    };
}

/// A key as it is stored, for a search.
trait Stored: Key {
    /// `bytes` are those of a string, or of a number from its low end.
    fn of(bytes: &[u8]) -> Self;
}
macro_rules! stored_numbers { ($($t:ty)*) => {$(
    impl Stored for $t {
        #[inline(always)]
        fn of(bytes: &[u8]) -> Self {
            let mut number = [0; size_of::<$t>()];
            number.copy_from_slice(bytes);
            Self::from_le_bytes(number)
        }
    }
)*}}
stored_numbers!(u8 u32 u64);
impl Stored for Str {
    /// Borrows the bytes.
    #[inline(always)]
    fn of(bytes: &[u8]) -> Self {
        Str {
            ptr: bytes.as_ptr(),
            len: bytes.len() as u32,
            cap: 0,
        }
    }
}
/// Borrows a string.
///
/// # Safety
/// `A` is what `stored!` finds for `K`.
#[inline(always)]
unsafe fn key<K: 'static, A: Stored>(key: &K) -> A {
    match text(key) {
        Some(bytes) => A::of(bytes),
        // SAFETY: both are numbers of one size, or a bool and its byte.
        None => unsafe { transmute_copy(key) },
    }
}

/// Number of different keys.
pub(crate) fn kernel_map_len(raw: RawMap) -> usize {
    // SAFETY: see the module.
    unsafe {
        let len = (*raw.list).len as usize;
        if len <= 1 {
            return len;
        }
        map::entries(*raw.list, raw.field).len()
    }
}

#[inline]
pub(crate) unsafe fn kernel_map_get_bytes<'msg, K: 'static, V: Proxied + 'static>(
    raw: RawMap,
    key: &[u8],
    codec: Option<KernelCodec<'_, V>>,
) -> Option<View<'msg, V>> {
    // SAFETY: see the module.
    unsafe {
        stored!(K => A, V, codec => B, {
            let entry = map::get::<A, B>(*raw.list, A::of(key).query())?;
            read::<V>((&raw const entry.value).cast(), codec)
        })
    }
}

/// The entries as views.
#[doc(hidden)]
pub struct KernelMapIter<'msg, K, V> {
    entries: Entries<'msg>,
    codec: Option<KernelCodec<'msg, V>>,
    of: PhantomData<fn() -> K>,
}
impl<'msg, K: Proxied, V: Proxied> Iterator for KernelMapIter<'msg, K, V> {
    type Item = (View<'msg, K>, View<'msg, V>);
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let entry = self.entries.next()?;
        // SAFETY: the entry has these types. Only a closed enum has values that
        // cannot be read, and the parser keeps them out of maps.
        unsafe {
            let value = entry.add(self.entries.value());
            Some((read::<K>(entry, None)?, read::<V>(value, self.codec)?))
        }
    }
    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.entries.size_hint()
    }
}
#[inline]
pub(crate) unsafe fn kernel_map_iter<'msg, K, V>(
    raw: RawMap,
    codec: Option<KernelCodec<'msg, V>>,
) -> KernelMapIter<'msg, K, V> {
    KernelMapIter {
        // SAFETY: see the module.
        entries: unsafe { map::entries(*raw.list, raw.field) },
        codec,
        of: PhantomData,
    }
}

#[inline]
pub(crate) unsafe fn kernel_map_get_mut<'msg, K: 'static, V: MutProxied + 'static>(
    raw: RawMap,
    key: &[u8],
    arena: &'msg Arena,
    codec: Option<KernelCodec<'_, V>>,
) -> Option<Mut<'msg, V>> {
    let h = arena.header();
    // SAFETY: see the module. Only messages have a mutable form.
    unsafe {
        let codec = codec.filter(|c| c.table().is_some())?;
        let node = stored!(K => A, {
            *map::get_mut::<A, *mut Node>(h, raw.list, A::of(key).query())?
        });
        codec.edit(node, h)
    }
}

/// True when the key is new.
#[inline]
pub(crate) unsafe fn kernel_map_insert<K: 'static, V: 'static>(
    raw: RawMap,
    new_key: K,
    value: V,
    arena: &Arena,
    codec: Option<KernelCodec<'_, V>>,
) -> bool {
    // SAFETY: see the module.
    unsafe { insert(arena.header(), raw, &new_key, value, codec) }
}
#[inline(always)]
unsafe fn insert<K: 'static, V: 'static>(
    h: *mut Header,
    RawMap { list, field }: RawMap,
    new_key: &K,
    value: V,
    codec: Option<KernelCodec<'_, V>>,
) -> bool {
    // SAFETY: see the module.
    unsafe {
        if let Some(bytes) = text(&value) {
            return stored!(K => A, {
                let query = key::<K, A>(new_key).query();
                if bytes.len() < node::KEEP_FROM {
                    map::insert_string::<A>(h, list, query, bytes)
                } else {
                    let (place, new) = map::string_place::<A>(h, list, query);
                    node::put_buffer(h, place, buffer(value));
                    new
                }
            });
        }
        stored!(K => A, V, codec => B, {
            let mut stored = MaybeUninit::<B>::uninit();
            store(value, stored.as_mut_ptr().cast(), h, codec);
            map::insert::<A, B>(h, list, key::<K, A>(new_key).query(), stored.assume_init(), field)
        })
    }
}

#[inline]
pub(crate) unsafe fn kernel_map_remove<K: 'static, V: 'static>(
    raw: RawMap,
    key: &[u8],
    arena: &Arena,
    codec: Option<KernelCodec<'_, V>>,
) -> bool {
    let h = arena.header();
    // SAFETY: see the module.
    unsafe {
        stored!(K => A, V, codec => B, {
            map::remove::<A, B>(h, raw.list, A::of(key).query(), raw.field).is_some()
        })
    }
}
pub(crate) unsafe fn kernel_map_clear(raw: RawMap, arena: &Arena) {
    // SAFETY: see the module.
    unsafe { map::clear(arena.header(), raw.list, raw.field) };
}

/// A map with these entries, whose keys differ.
pub(super) unsafe fn new_map<K: 'static, V: 'static>(
    h: *mut Header,
    field: &'static Field,
    pairs: Vec<(K, V)>,
    codec: Option<KernelCodec<'_, V>>,
) -> List {
    let mut list = List::EMPTY;
    // SAFETY: see the module.
    unsafe {
        stored!(K => A, V, codec => B, map::reserve::<A, B>(h, &mut list, pairs.len()));
        let raw = RawMap::new(&mut list, field);
        for (key, value) in pairs {
            insert(h, raw, &key, value, codec);
        }
    }
    list
}
