//! Map fields.
//!
//! A map is a dense array of [`Entry`]s in a [`List`] header, in no promised
//! order. Up to `SMALL` entries are searched one by one. Larger maps get an
//! `index::Index`, when something first needs it.
//!
//! ```text
//! [ Head | entry 0 | entry 1 | ... ]
//!          ^ List::ptr
//! ```
//!
//! # Entries with the same key
//!
//! The last one on the wire wins. The parser takes care of that in small maps.
//! In a large map it only appends, and whoever builds the index finds the
//! entries that count. Until then `List::len` can be too large. So:
//!
//! | `Head::index` | entries | keys |
//! |---|---|---|
//! | null | at most `SMALL` | are different |
//! | null | more | may repeat |
//! | set, nothing hidden | any | are different |
//! | set, some hidden | more than `SMALL` | repeat, see `Index::hidden` |
//!
//! Every function here handles all four. Encoding writes all entries of a map
//! without an index, which means the same on the wire. A change first removes
//! the hidden ones, see `edit::prepare`.
//!
//! # Readers on several threads
//!
//! The first reader of a large map builds the index and publishes it with one
//! compare-and-swap. A thread that comes second frees what it built. The memory
//! goes to the message through `Header::attach`. Nothing else changes.
//!
//! # Safety
//!
//! `list` is the field of a live message and `K`, `V` are the types of its keys
//! and values: `u8` for bool, `u32` and `u64` for the numbers of that width,
//! [`Str`], and `*mut Node`. Functions that take `*mut List` need the only access
//! to the message, whose header is `h`. The caller got the list from
//! [`node::list_mut`](super::node::list_mut), so the message counts as changed.
use super::block::{Header, SLACK, out_of_memory, up8};
use super::copy;
use super::index::{Index, Place, Seed};
use super::node::{List, Node, Str, put, touch};
use super::table::{Field, Kind, Table};
use std::marker::PhantomData;
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

/// Largest map without an index.
pub(super) const SMALL: usize = 8;

/// One entry. A value follows its key at the next aligned place.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Entry<K, V> {
    pub key: K,
    pub value: V,
}

/// Before the first entry of every map that has space.
#[repr(C, align(8))]
pub(super) struct Head {
    index: AtomicPtr<Index>,
    /// A header whose chunk belongs to the message. See [`Header::attach`].
    home: *mut Header,
    /// Entries whose key and value the parser still has to fill in.
    pub(super) pending: u32,
}
/// Entries that do not count, a bit for each, or null. See [`is_hidden`].
pub(super) unsafe fn hidden(list: List) -> *const u64 {
    // SAFETY: by the contract.
    unsafe {
        let index = index(list);
        if index.is_null() {
            ptr::null()
        } else {
            (*index).hidden
        }
    }
}
#[inline(always)]
pub(super) unsafe fn is_hidden(hidden: *const u64, i: usize) -> bool {
    // SAFETY: the bitmap has a bit for every entry.
    !hidden.is_null() && unsafe { *hidden.add(i / 64) >> (i % 64) & 1 != 0 }
}
/// Bytes before the first entry.
pub(super) const HEAD: usize = up8(size_of::<Head>());

#[inline(always)]
pub(super) fn head(list: List) -> *mut Head {
    debug_assert!(!list.ptr.is_null());
    list.ptr.wrapping_sub(HEAD).cast()
}
/// Null for a map without space, too.
#[inline(always)]
pub(super) unsafe fn index(list: List) -> *mut Index {
    if list.ptr.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: a head comes before the entries. Acquire makes the contents of an
    // index visible that another thread built.
    unsafe { (*head(list)).index.load(Ordering::Acquire) }
}
/// Makes a head at the start of the space of a map.
pub(super) unsafe fn write_head(space: *mut u8, h: *mut Header) {
    // SAFETY: the caller has at least `HEAD` bytes there.
    unsafe {
        space.cast::<Head>().write(Head {
            index: AtomicPtr::new(ptr::null_mut()),
            home: h,
            pending: 0,
        });
    }
}

/// The types of a map field, as the table says them.
#[derive(Clone, Copy)]
pub(super) struct Shape {
    pub(super) key: &'static Field,
    pub(super) value: &'static Field,
    /// Where the value is in an entry.
    pub(super) offset: usize,
    /// Bytes of an entry.
    pub(super) width: usize,
}
impl Shape {
    #[inline(always)]
    pub(super) unsafe fn of(f: &Field) -> Shape {
        debug_assert!(f.is(Field::MAP));
        // SAFETY: a map field has the table of its entries, with two fields.
        let fields = unsafe { f.table() }.fields;
        let (key, value) = (&fields[0], &fields[1]);
        let (offset, width) = Shape::places(key.kind, value.kind);
        Shape {
            key,
            value,
            offset,
            width,
        }
    }
    /// Where the value is in an entry of these kinds, and the size of the entry.
    #[inline(always)]
    pub(super) const fn places(k: Kind, v: Kind) -> (usize, usize) {
        let offset = k.width().next_multiple_of(v.align());
        let align = if k.align() > v.align() {
            k.align()
        } else {
            v.align()
        };
        (offset, (offset + v.width()).next_multiple_of(align))
    }
    #[inline(always)]
    pub(super) fn value_is_message(self) -> bool {
        matches!(self.value.kind, Kind::Msg | Kind::Group)
    }
    /// Bytes that a map with space for `cap` entries takes.
    pub(super) fn space(self, cap: usize) -> usize {
        HEAD + up8(cap * self.width)
    }
}
/// Runs `$e` with `$K` as the key type for this kind.
macro_rules! with_key {
    ($kind:expr, $K:ident => $e:expr) => {
        match $kind {
            Kind::Str | Kind::Bytes => {
                type $K = Str;
                $e
            }
            kind => match kind.width() {
                1 => {
                    type $K = u8;
                    $e
                }
                4 => {
                    type $K = u32;
                    $e
                }
                _ => {
                    type $K = u64;
                    $e
                }
            },
        }
    };
}

mod any;
mod edit;
pub use any::{Entries, append, entries, lookup};
pub use edit::*;

/// A key as it is stored.
///
/// # Safety
/// Implemented for the types that [`Kind`] stores for keys, and only here.
pub unsafe trait Key: Copy {
    /// A key as a program gives it.
    type Query<'q>: Copy;
    /// # Safety
    /// A stored string is live for `'q`.
    unsafe fn query<'q>(self) -> Self::Query<'q>;
    /// # Safety
    /// A stored string is live.
    unsafe fn is(self, q: Self::Query<'_>) -> bool;
    /// The first of `len` keys that is `q`. They are `width` bytes apart.
    ///
    /// # Safety
    /// All of them are live.
    #[inline(always)]
    unsafe fn search(
        first: *const u8,
        width: usize,
        len: usize,
        q: Self::Query<'_>,
    ) -> Option<usize> {
        // SAFETY: by the contract.
        unsafe { (0..len).find(|i| (*first.add(i * width).cast::<Self>()).is(q)) }
    }
    #[doc(hidden)]
    #[expect(private_interfaces, reason = "sealed by its unsafe contract")]
    fn hash(q: Self::Query<'_>, seed: Seed) -> u64;
    /// The key for a new entry. Copies a string.
    ///
    /// # Safety
    /// The caller has the only access to the message of `h`.
    unsafe fn store(h: *mut Header, q: Self::Query<'_>) -> Self;
    /// Bytes that go to waste with this key.
    fn space(self) -> usize;
}
macro_rules! number_key { ($($t:ty)*) => {$(
    // SAFETY: a number is its own query.
    unsafe impl Key for $t {
        type Query<'q> = $t;
        #[inline(always)]
        unsafe fn query<'q>(self) -> Self::Query<'q> {
            self
        }
        #[inline(always)]
        unsafe fn is(self, q: $t) -> bool {
            self == q
        }
        #[inline(always)]
        #[expect(private_interfaces, reason = "as in the trait")]
        fn hash(q: $t, seed: Seed) -> u64 {
            seed.number(q as u64)
        }
        #[inline(always)]
        unsafe fn store(_: *mut Header, q: $t) -> $t {
            q
        }
        #[inline(always)]
        fn space(self) -> usize {
            0
        }
    }
)*}}
number_key!(u8 u32 u64);
// SAFETY: strings compare by content.
unsafe impl Key for Str {
    type Query<'q> = &'q [u8];
    #[inline(always)]
    unsafe fn query<'q>(self) -> Self::Query<'q> {
        // SAFETY: by the contract.
        unsafe { self.as_slice() }
    }
    #[inline(always)]
    unsafe fn is(self, q: &[u8]) -> bool {
        // SAFETY: by the contract.
        self.len as usize == q.len() && unsafe { same(self.ptr, q) }
    }
    /// Compares the ends of all keys first, without unpredictable branches.
    #[inline(always)]
    unsafe fn search(first: *const u8, width: usize, len: usize, q: &[u8]) -> Option<usize> {
        let n = q.len();
        // SAFETY: by the contract. The reads lie inside strings of `n` bytes.
        unsafe {
            let is = |i: usize| (*first.add(i * width).cast::<Str>()).is(q);
            if n < 8 || len > SMALL {
                return (0..len).find(|&i| is(i));
            }
            let end = |p: *const u8| p.add(n - 8).cast::<u64>().read_unaligned();
            let last = end(q.as_ptr());
            let mut maybe = 0u32;
            for i in 0..len {
                let s = first.add(i * width).cast::<Str>();
                maybe |= u32::from((*s).len as usize == n && end((*s).ptr) == last) << i;
            }
            while maybe != 0 {
                let i = maybe.trailing_zeros() as usize;
                if is(i) {
                    return Some(i);
                }
                maybe &= maybe - 1;
            }
            None
        }
    }
    #[inline(always)]
    #[expect(private_interfaces, reason = "as in the trait")]
    fn hash(q: &[u8], seed: Seed) -> u64 {
        seed.bytes(q)
    }
    #[inline(always)]
    unsafe fn store(h: *mut Header, q: &[u8]) -> Str {
        let mut s = Str::EMPTY;
        // SAFETY: by the contract.
        unsafe { put(h, &raw mut s, q) };
        s
    }
    #[inline(always)]
    fn space(self) -> usize {
        self.cap as usize
    }
}
/// Compares `q` to as many bytes at `p`, without a call for up to 16.
#[inline(always)]
unsafe fn same(p: *const u8, q: &[u8]) -> bool {
    let (n, q) = (q.len(), q.as_ptr());
    // SAFETY: every read lies inside the first `n` bytes.
    unsafe {
        macro_rules! ends {
            ($t:ty) => {{
                let k = n - size_of::<$t>();
                let differ = |i: usize| {
                    p.add(i).cast::<$t>().read_unaligned() ^ q.add(i).cast::<$t>().read_unaligned()
                };
                differ(0) | differ(k) == 0
            }};
        }
        match n {
            0 => true,
            1..=3 => *p == *q && *p.add(n - 1) == *q.add(n - 1) && *p.add(n / 2) == *q.add(n / 2),
            4..=7 => ends!(u32),
            8..=16 => ends!(u64),
            _ => std::slice::from_raw_parts(p, n) == std::slice::from_raw_parts(q, n),
        }
    }
}

#[inline(always)]
unsafe fn key_at<K: Key>(list: List, width: usize, i: usize) -> *mut K {
    // SAFETY: the caller stays below the capacity. Keys come first in entries.
    unsafe { list.ptr.add(i * width).cast() }
}
#[inline(always)]
unsafe fn find_small<K: Key>(list: List, width: usize, q: K::Query<'_>) -> Option<usize> {
    // SAFETY: the first `len` keys are initialized.
    unsafe { K::search(list.ptr, width, list.len as usize, q) }
}
/// The entry with this key.
#[inline(always)]
pub unsafe fn get<'a, K: Key, V>(list: List, q: K::Query<'_>) -> Option<&'a Entry<K, V>> {
    let width = size_of::<Entry<K, V>>();
    // SAFETY: by the contract. The index has positions below `len`.
    unsafe {
        let mut index = index(list);
        let i = if index.is_null() {
            if list.len as usize <= SMALL {
                let i = find_small::<K>(list, width, q)?;
                return Some(&*list.ptr.cast::<Entry<K, V>>().add(i));
            }
            index = publish::<K>(list, width);
            find_large::<K>(index, list, width, q)?.0
        } else {
            find_large::<K>(index, list, width, q)?.0
        };
        Some(&*list.ptr.cast::<Entry<K, V>>().add(i))
    }
}
#[inline(always)]
unsafe fn find_large<K: Key>(
    index: *const Index,
    list: List,
    width: usize,
    q: K::Query<'_>,
) -> Option<(usize, Place, u64)> {
    // SAFETY: by the contract.
    unsafe {
        let hash = K::hash(q, Index::seed(index));
        let found = Index::find(index, hash, |i| (*key_at::<K>(list, width, i)).is(q));
        found.map(|(i, place)| (i, place, hash))
    }
}

/// Number of different keys. Builds the index of a large map.
#[inline(always)]
pub unsafe fn len<K: Key, V>(list: List) -> usize {
    if list.len as usize <= SMALL {
        return list.len as usize;
    }
    // SAFETY: by the contract.
    unsafe {
        let index = ready::<K>(list, size_of::<Entry<K, V>>());
        (list.len - (*index).hidden_len) as usize
    }
}
/// The index of a map with more than [`SMALL`] entries.
#[inline(always)]
unsafe fn ready<K: Key>(list: List, width: usize) -> *mut Index {
    // SAFETY: by the contract.
    unsafe {
        let index = index(list);
        if index.is_null() {
            publish::<K>(list, width)
        } else {
            index
        }
    }
}

/// The entries of a map.
pub struct Iter<'a, K, V> {
    at: *const Entry<K, V>,
    /// Entries still to come.
    left: usize,
    /// Position of `at`, where some are hidden.
    i: usize,
    hidden: *const u64,
    map: PhantomData<&'a Entry<K, V>>,
}
// SAFETY: shared entries that nobody changes for `'a`.
unsafe impl<K, V> Send for Iter<'_, K, V> {}
// SAFETY: as above.
unsafe impl<K, V> Sync for Iter<'_, K, V> {}
impl<K, V> Clone for Iter<'_, K, V> {
    fn clone(&self) -> Self {
        Iter { ..*self }
    }
}
/// The caller chooses `'a`: the map does not change for that long. Builds the
/// index of a large map, which knows repeated keys.
#[inline(always)]
pub unsafe fn iter<'a, K: Key, V>(list: List) -> Iter<'a, K, V> {
    let mut iter = Iter {
        at: list.ptr.cast(),
        left: list.len as usize,
        i: 0,
        hidden: ptr::null(),
        map: PhantomData,
    };
    if iter.left > SMALL {
        // SAFETY: by the contract.
        unsafe {
            let index = ready::<K>(list, size_of::<Entry<K, V>>());
            iter.hidden = (*index).hidden;
            iter.left -= (*index).hidden_len as usize;
        }
    }
    iter
}
impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = &'a Entry<K, V>;
    #[inline(always)]
    fn next(&mut self) -> Option<&'a Entry<K, V>> {
        if self.left == 0 {
            return None;
        }
        // SAFETY: at least one entry that is not hidden follows.
        unsafe {
            if !self.hidden.is_null() {
                while *self.hidden.add(self.i / 64) >> (self.i % 64) & 1 != 0 {
                    self.i += 1;
                    self.at = self.at.add(1);
                }
                self.i += 1;
            }
            let entry = &*self.at;
            self.at = self.at.add(1);
            self.left -= 1;
            Some(entry)
        }
    }
    #[inline(always)]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
    // One test for hidden entries, if there are none.
    #[inline(always)]
    fn fold<A, F: FnMut(A, &'a Entry<K, V>) -> A>(mut self, mut acc: A, mut f: F) -> A {
        if !self.hidden.is_null() {
            for entry in self.by_ref() {
                acc = f(acc, entry);
            }
            return acc;
        }
        for i in 0..self.left {
            // SAFETY: `left` entries follow.
            acc = f(acc, unsafe { &*self.at.add(i) });
        }
        acc
    }
}
impl<K, V> ExactSizeIterator for Iter<'_, K, V> {}
impl<K, V> std::iter::FusedIterator for Iter<'_, K, V> {}

/// Builds the index while others may read the map.
#[cold]
#[inline(never)]
unsafe fn publish<K: Key>(list: List, width: usize) -> *mut Index {
    // SAFETY: the entries do not change, and nobody else sees the new index
    // before it is complete.
    unsafe {
        let count = list.len as usize;
        let new = |seed| {
            let p = Header::loose(Index::size(count));
            if p.is_null() {
                out_of_memory(Index::size(count));
            }
            Index::write(p, count, seed)
        };
        let mut index = new(Seed::fast());
        let mut hidden = fill::<K>(index, list, width);
        if hidden.is_err() {
            Header::detach(index.cast());
            index = new(Index::strong());
            hidden = fill::<K>(index, list, width);
        }
        let (bits, hidden_len) = hidden.unwrap_or_default();
        let mut bitmap = ptr::null_mut();
        if hidden_len != 0 {
            bitmap = Header::loose(bits.len() * 8).cast::<u64>();
            if bitmap.is_null() {
                out_of_memory(bits.len() * 8);
            }
            bitmap.copy_from_nonoverlapping(bits.as_ptr(), bits.len());
            (*index).hidden = bitmap;
            (*index).hidden_len = hidden_len;
        }
        let head = head(list);
        let result = (*head).index.compare_exchange(
            ptr::null_mut(),
            index,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        let give = |p: *mut u8| {
            if p.is_null() {
            } else if result.is_ok() {
                Header::attach((*head).home, p);
            } else {
                Header::detach(p);
            }
        };
        give(index.cast());
        give(bitmap.cast());
        result.err().unwrap_or(index)
    }
}
/// Fills an index from the entries. Returns the hidden ones and their number,
/// or an error when the seed is a bad one.
unsafe fn fill<K: Key>(index: *mut Index, list: List, width: usize) -> Result<(Vec<u64>, u32), ()> {
    let mut hidden = (Vec::new(), 0);
    // SAFETY: by the contract. The index has room for all entries.
    unsafe {
        for i in 0..list.len as usize {
            let q = (*key_at::<K>(list, width, i)).query();
            let hash = K::hash(q, Index::seed(index));
            let is = |i| (*key_at::<K>(list, width, i)).is(q);
            match Index::find_or_free(index, hash, is) {
                Ok((old, place)) => {
                    hidden.0.resize((list.len as usize).div_ceil(64), 0);
                    hidden.0[old / 64] |= 1 << (old % 64);
                    hidden.1 += 1;
                    place.set(i);
                }
                Err(free) => {
                    if !Index::add(index, free, hash, i) {
                        return Err(());
                    }
                }
            }
        }
    }
    Ok(hidden)
}
/// The position of a key among at most [`SMALL`] entries. `key` is one of the
/// same kind.
#[inline(always)]
pub(super) unsafe fn position(list: List, shape: Shape, key: *const u8) -> Option<usize> {
    // SAFETY: by the contract.
    unsafe {
        with_key!(shape.key.kind, K => {
            find_small::<K>(list, shape.width, (*key.cast::<K>()).query())
        })
    }
}
