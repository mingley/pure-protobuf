//! Map fields.
//!
//! A map is a dense array of [`Entry`]s in a [`List`] header, in no promised
//! order. Up to [`SMALL`] entries are searched one by one. Larger maps get an
//! [`Index`](super::index), when something first needs it.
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
//! the hidden ones, see [`prepare`].
//!
//! # Readers on several threads
//!
//! The first reader of a large map builds the index and publishes it with one
//! compare-and-swap. A thread that comes second frees what it built. The memory
//! goes to the message through [`Header::attach`]. Nothing else changes.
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
        let [key, value] = fields else {
            unreachable!("a map entry has two fields")
        };
        let (k, v) = (key.kind, value.kind);
        let offset = k.width().next_multiple_of(v.align());
        let align = if k.align() > v.align() {
            k.align()
        } else {
            v.align()
        };
        Shape {
            key,
            value,
            offset,
            width: (offset + v.width()).next_multiple_of(align),
        }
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

// ---------------------------------------------------------------- reading

#[inline(always)]
unsafe fn key_at<K: Key>(list: List, width: usize, i: usize) -> *mut K {
    // SAFETY: the caller stays below the capacity. Keys come first in entries.
    unsafe { list.ptr.add(i * width).cast() }
}
#[inline(always)]
unsafe fn find_small<K: Key>(list: List, width: usize, q: K::Query<'_>) -> Option<usize> {
    // SAFETY: the first `len` keys are initialized.
    unsafe { (0..list.len as usize).find(|&i| (*key_at::<K>(list, width, i)).is(q)) }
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
    /// Entries from `at` on, with hidden ones.
    rest: usize,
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
        rest: list.len as usize,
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
                    self.rest -= 1;
                    self.at = self.at.add(1);
                }
                self.i += 1;
            }
            let entry = &*self.at;
            self.at = self.at.add(1);
            self.rest -= 1;
            self.left -= 1;
            Some(entry)
        }
    }
    #[inline(always)]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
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
            let old = Index::find(index, hash, |i| (*key_at::<K>(list, width, i)).is(q));
            if let Some((old, place)) = old {
                hidden.0.resize((list.len as usize).div_ceil(64), 0);
                hidden.0[old / 64] |= 1 << (old % 64);
                hidden.1 += 1;
                place.set(i);
            } else if !Index::add(index, hash, i) {
                return Err(());
            }
        }
    }
    Ok(hidden)
}

// ---------------------------------------------------------------- writing

/// Makes the map ready for changes: hidden entries go away, and a map of more
/// than [`SMALL`] entries has an index with room for one more.
#[inline(always)]
unsafe fn prepare<K: Key>(h: *mut Header, list: *mut List, width: usize) -> *mut Index {
    // SAFETY: by the contract.
    unsafe {
        let index = index(*list);
        let len = (*list).len as usize;
        if index.is_null() {
            if len < SMALL {
                return index;
            }
        } else if len < Index::room(index) && (*index).hidden_len == 0 {
            return index;
        }
        rebuild::<K>(h, list, width, len + 1)
    }
}
/// A new index for `room` entries.
#[cold]
#[inline(never)]
unsafe fn rebuild<K: Key>(
    h: *mut Header,
    list: *mut List,
    width: usize,
    room: usize,
) -> *mut Index {
    // SAFETY: the caller is the only owner. The map has space, since it is not
    // empty.
    unsafe {
        let old = index(*list);
        let mut seed = Seed::fast();
        if !old.is_null() {
            seed = Index::seed(old);
            if (*old).hidden_len != 0 {
                remove_hidden(list, width, (*old).hidden);
            }
            Header::waste(h, Index::bytes(old));
        }
        loop {
            let p = Header::alloc(h, Index::size(room));
            let new = Index::write(p, room, seed);
            if refill::<K>(new, list, width) {
                (*head(*list)).index = AtomicPtr::new(new);
                return new;
            }
            Header::waste(h, Index::size(room));
            seed = Index::strong();
        }
    }
}
/// Closes the gaps of hidden entries.
unsafe fn remove_hidden(list: *mut List, width: usize, hidden: *const u64) {
    // SAFETY: the bitmap has a bit for every entry.
    unsafe {
        let mut kept = 0;
        for i in 0..(*list).len as usize {
            if *hidden.add(i / 64) >> (i % 64) & 1 == 0 {
                move_entry(*list, width, i, kept);
                kept += 1;
            }
        }
        (*list).len = kept as u32;
    }
}
#[inline(always)]
unsafe fn move_entry(list: List, width: usize, from: usize, to: usize) {
    if from != to {
        // SAFETY: both are below the capacity.
        unsafe {
            ptr::copy_nonoverlapping(list.ptr.add(from * width), list.ptr.add(to * width), width);
        }
    }
}
/// Fills a new index. An entry whose key is known takes the place of the old
/// one. False when the seed is a bad one.
unsafe fn refill<K: Key>(index: *mut Index, list: *mut List, width: usize) -> bool {
    // SAFETY: by the contract.
    unsafe {
        let (all, len) = (*list, (*list).len as usize);
        let (mut kept, mut good) = (0, true);
        for i in 0..len {
            let q = (*key_at::<K>(all, width, i)).query();
            let hash = K::hash(q, Index::seed(index));
            match Index::find(index, hash, |i| (*key_at::<K>(all, width, i)).is(q)) {
                Some((old, _)) => move_entry(all, width, i, old),
                None => {
                    move_entry(all, width, i, kept);
                    good &= Index::add(index, hash, kept);
                    kept += 1;
                }
            }
        }
        (*list).len = kept as u32;
        good
    }
}

/// Finds the entry with this key, or adds one. The flag is true for a new entry,
/// whose value the caller has to write at once.
#[inline(always)]
pub unsafe fn entry<K: Key, V>(
    h: *mut Header,
    list: *mut List,
    q: K::Query<'_>,
) -> (*mut Entry<K, V>, bool) {
    let width = size_of::<Entry<K, V>>();
    // SAFETY: by the contract. The new key is stored before the entry counts.
    unsafe {
        let mut index = index(*list);
        let mut hash = 0;
        if index.is_null() && (*list).len as usize <= SMALL {
            if let Some(i) = find_small::<K>(*list, width, q) {
                return ((*list).ptr.cast::<Entry<K, V>>().add(i), false);
            }
            if (*list).len as usize == SMALL {
                index = prepare::<K>(h, list, width);
                hash = K::hash(q, Index::seed(index));
            }
        } else {
            index = prepare::<K>(h, list, width);
            hash = K::hash(q, Index::seed(index));
            let is = |i| (*key_at::<K>(*list, width, i)).is(q);
            if let Some((i, _)) = Index::find(index, hash, is) {
                return ((*list).ptr.cast::<Entry<K, V>>().add(i), false);
            }
        }
        let len = (*list).len as usize;
        if len == (*list).cap as usize {
            reserve_space(h, list, 1, width);
        }
        let entry = (*list).ptr.cast::<Entry<K, V>>().add(len);
        (&raw mut (*entry).key).write(K::store(h, q));
        (*list).len += 1;
        if !index.is_null() && !Index::add(index, hash, len) {
            // The value is not there yet, but no entry moves.
            rebuild_strong::<K>(h, list, width);
        }
        (entry, true)
    }
}
/// Leaves a hash that an attacker seems to know.
#[cold]
#[inline(never)]
unsafe fn rebuild_strong<K: Key>(h: *mut Header, list: *mut List, width: usize) {
    // SAFETY: by the contract. All keys are different, so no entry moves.
    unsafe {
        let old = index(*list);
        let room = Index::room(old);
        Header::waste(h, Index::bytes(old));
        let new = Index::write(Header::alloc(h, Index::size(room)), room, Index::strong());
        refill::<K>(new, list, width);
        (*head(*list)).index = AtomicPtr::new(new);
    }
}
/// Space for `extra` more entries. Does not touch the index.
#[inline(never)]
unsafe fn reserve_space(h: *mut Header, list: *mut List, extra: usize, width: usize) {
    // SAFETY: old entries are copied to space that is large enough.
    unsafe {
        let (len, cap) = ((*list).len as usize, (*list).cap as usize);
        let need = len.checked_add(extra).filter(|&n| n <= super::MAX_LEN);
        let new = need.map(|n| n.max((cap * 2).min(super::MAX_LEN)).max(4));
        let sizes = new.and_then(|n| {
            let bytes = n.checked_mul(width)?.checked_add(HEAD + SLACK)?;
            Some((n, up8(bytes - SLACK)))
        });
        let Some((new, bytes)) = sizes else {
            super::node::capacity_overflow()
        };
        let old = up8(cap * width);
        let end = (*list).ptr.wrapping_add(old);
        let last = cap != 0 && ptr::eq(end, (*h).cur);
        let more = bytes - HEAD - old;
        if last && (*h).end.addr() - (*h).cur.addr() >= more {
            (*h).cur = (*h).cur.add(more);
        } else {
            let p = Header::alloc(h, bytes);
            write_head(p, h);
            if cap != 0 {
                (*p.cast::<Head>()).index = AtomicPtr::new(index(*list));
                ptr::copy_nonoverlapping((*list).ptr, p.add(HEAD), len * width);
                Header::waste(h, HEAD + old);
            }
            (*list).ptr = p.add(HEAD);
        }
        (*list).cap = new as u32;
    }
}
/// Space for `extra` more entries.
pub unsafe fn reserve<K: Key, V>(h: *mut Header, list: *mut List, extra: usize) {
    let width = size_of::<Entry<K, V>>();
    // SAFETY: by the contract.
    unsafe {
        if extra > (*list).cap as usize - (*list).len as usize {
            reserve_space(h, list, extra, width);
        }
        let need = (*list).len as usize + extra;
        let index = index(*list);
        if need > SMALL && (index.is_null() || Index::room(index) < need) {
            rebuild::<K>(h, list, width, need);
        }
    }
}

/// Sets a number, or a message whose memory was joined to `h`. True when the key
/// is new.
#[inline(always)]
pub unsafe fn insert<K: Key, V: Value>(
    h: *mut Header,
    list: *mut List,
    q: K::Query<'_>,
    v: V,
    f: &Field,
) -> bool {
    // SAFETY: by the contract.
    unsafe {
        let (entry, new) = entry::<K, V>(h, list, q);
        if !new && V::POINTS {
            waste_values(h, (&raw const (*entry).value).cast(), 1, f);
        }
        (&raw mut (*entry).value).write(v);
        new
    }
}
/// Sets a string. It is copied, to the space of the old one if it fits.
#[inline(always)]
pub unsafe fn insert_string<K: Key>(
    h: *mut Header,
    list: *mut List,
    q: K::Query<'_>,
    v: &[u8],
) -> bool {
    // SAFETY: by the contract. An empty string is valid if `put` panics.
    unsafe {
        let (entry, new) = entry::<K, Str>(h, list, q);
        if new {
            (&raw mut (*entry).value).write(Str::EMPTY);
        }
        put(h, &raw mut (*entry).value, v);
        new
    }
}
/// The value for changes. A message counts as changed after this.
#[inline(always)]
pub unsafe fn get_mut<K: Key, V: Value>(
    h: *mut Header,
    list: *mut List,
    q: K::Query<'_>,
) -> Option<*mut V> {
    let width = size_of::<Entry<K, V>>();
    // SAFETY: by the contract.
    unsafe {
        let i = find_mut::<K>(h, list, width, q)?.0;
        let value = &raw mut (*(*list).ptr.cast::<Entry<K, V>>().add(i)).value;
        if V::MESSAGE {
            touch(*value.cast::<*mut Node>());
        }
        Some(value)
    }
}
/// The position of a key, and what the index knows about it.
#[inline(always)]
unsafe fn find_mut<K: Key>(
    h: *mut Header,
    list: *mut List,
    width: usize,
    q: K::Query<'_>,
) -> Option<(usize, Option<(Place, u64)>)> {
    // SAFETY: by the contract.
    unsafe {
        let mut index = index(*list);
        if index.is_null() {
            if (*list).len as usize <= SMALL {
                return find_small::<K>(*list, width, q).map(|i| (i, None));
            }
            index = rebuild::<K>(h, list, width, (*list).len as usize);
        } else if (*index).hidden_len != 0 {
            index = rebuild::<K>(h, list, width, (*list).len as usize);
        }
        let (i, place, hash) = find_large::<K>(index, *list, width, q)?;
        Some((i, Some((place, hash))))
    }
}
/// Removes an entry and returns it. Its strings and messages stay readable until
/// the message changes again. The last entry takes its place.
#[inline(always)]
pub unsafe fn remove<K: Key, V: Value>(
    h: *mut Header,
    list: *mut List,
    q: K::Query<'_>,
    f: &Field,
) -> Option<Entry<K, V>> {
    let width = size_of::<Entry<K, V>>();
    // SAFETY: by the contract.
    unsafe {
        let (i, place) = find_mut::<K>(h, list, width, q)?;
        let gone = (*list).ptr.cast::<Entry<K, V>>().add(i).read();
        let last = (*list).len as usize - 1;
        if let Some((place, hash)) = place {
            let index = index(*list);
            Index::remove(index, hash, place);
            if i != last {
                let moved = (*key_at::<K>(*list, width, last)).query();
                let hash = K::hash(moved, Index::seed(index));
                if let Some(place) = Index::place_of(index, hash, last) {
                    place.set(i);
                }
            }
        }
        move_entry(*list, width, last, i);
        (*list).len = last as u32;
        Header::waste(h, gone.key.space());
        if V::POINTS {
            waste_values(h, (&raw const gone.value).cast(), 1, f);
        }
        Some(gone)
    }
}
/// Removes all entries and keeps the space.
#[inline]
pub unsafe fn clear(h: *mut Header, list: *mut List, f: &Field) {
    // SAFETY: by the contract.
    unsafe {
        let len = (*list).len as usize;
        if len == 0 {
            return;
        }
        let shape = Shape::of(f);
        if !(shape.key.kind.is_scalar() && shape.value.kind.is_scalar()) {
            Header::waste(h, contents(*list, shape));
        }
        let index = index(*list);
        if !index.is_null() {
            // A large index that was hardly used is not worth keeping: to clear
            // it takes longer than it took to fill it.
            if (*index).hidden_len != 0 || Index::room(index) / 16 > len {
                Header::waste(h, Index::bytes(index));
                (*head(*list)).index = AtomicPtr::new(ptr::null_mut());
            } else {
                Index::clear(index);
            }
        }
        (*list).len = 0;
    }
}
/// Counts the space behind `n` values of the map field `f`.
#[inline(never)]
unsafe fn waste_values(h: *mut Header, first: *const u8, n: usize, f: &Field) {
    // SAFETY: by the contract.
    unsafe { Header::waste(h, copy::owned_by(first, n, Shape::of(f).value)) }
}
/// Space of the strings and messages of all entries.
pub(super) unsafe fn contents(list: List, shape: Shape) -> usize {
    let mut usage = copy::Usage::default();
    let mut todo = Vec::new();
    // SAFETY: by the contract.
    unsafe {
        usage.entries(list, shape);
        copy::entry_messages(list, shape, &mut todo);
        usage.tree(&mut todo);
    }
    usage.owned
}

/// A value as it is stored.
///
/// # Safety
/// The constants fit the type.
pub unsafe trait Value: Copy {
    /// It refers to other memory.
    const POINTS: bool = false;
    const MESSAGE: bool = false;
}
// SAFETY: plain numbers.
unsafe impl Value for u8 {}
// SAFETY: as above.
unsafe impl Value for u32 {}
// SAFETY: as above.
unsafe impl Value for u64 {}
// SAFETY: strings have space of their own.
unsafe impl Value for Str {
    const POINTS: bool = true;
}
// SAFETY: only messages are stored as pointers to nodes.
unsafe impl Value for *mut Node {
    const POINTS: bool = true;
    const MESSAGE: bool = true;
}

/// The message for a key, created when it is missing. `t` is its type.
#[inline(always)]
pub unsafe fn message_mut<K: Key>(
    h: *mut Header,
    list: *mut List,
    q: K::Query<'_>,
    t: &Table,
) -> *mut Node {
    // SAFETY: by the contract.
    unsafe {
        let (entry, new) = entry::<K, *mut Node>(h, list, q);
        if new {
            (*entry).value = super::node::new_node(h, t);
        }
        touch((*entry).value);
        (*entry).value
    }
}
/// Sets copies of all entries of `from`, a map of the same type `f` that is not
/// `list`. Entries with a known key replace the old value.
pub unsafe fn extend<K: Key, V: Value>(h: *mut Header, list: *mut List, from: List, f: &Field) {
    // SAFETY: by the contract. `V` tells what the value is.
    unsafe {
        let entries = iter::<K, V>(from);
        reserve::<K, V>(h, list, entries.len());
        for old in entries {
            let q = old.key.query();
            let value = &raw const old.value;
            if V::MESSAGE {
                let t = Shape::of(f).value.table();
                let copy = copy::node_into(h, *value.cast(), t);
                insert::<K, *mut Node>(h, list, q, copy, f);
            } else if V::POINTS {
                insert_string::<K>(h, list, q, (*value.cast::<Str>()).as_slice());
            } else {
                insert::<K, V>(h, list, q, *value, f);
            }
        }
    }
}

/// Gives a byte copy of a map header its own entries, without hidden ones. The
/// strings and messages of the entries stay shared. A copied index saves the
/// search for keys that comes with most changes.
pub(super) unsafe fn copy_entries(h: *mut Header, list: *mut List, shape: Shape) {
    // SAFETY: the old entries are live and do not change.
    unsafe {
        let (old, width) = (*list, shape.width);
        *list = List::EMPTY;
        if old.len == 0 {
            return;
        }
        let from = index(old);
        reserve_space(h, list, old.len as usize, width);
        (*list).len = old.len;
        ptr::copy_nonoverlapping(old.ptr, (*list).ptr, old.len as usize * width);
        if from.is_null() {
        } else if (*from).hidden_len != 0 {
            remove_hidden(list, width, (*from).hidden);
        } else {
            let p = Header::alloc(h, Index::size(Index::room(from)));
            (*head(*list)).index = AtomicPtr::new(Index::copy_to(from, p));
        }
    }
}
/// Removes entries with an earlier key among the first [`SMALL`]. Used by the
/// parser, whose entries all are filled in.
pub(super) unsafe fn settle_small(list: *mut List, shape: Shape) {
    // SAFETY: by the contract.
    unsafe {
        let (all, len) = (*list, (*list).len as usize);
        debug_assert!(len <= SMALL);
        let mut kept = 0;
        with_key!(shape.key.kind, K => for i in 0..len {
            let q = (*key_at::<K>(all, shape.width, i)).query();
            let before = List { len: kept, ..all };
            let to = find_small::<K>(before, shape.width, q);
            move_entry(all, shape.width, i, to.unwrap_or(kept as usize));
            kept += to.is_none() as u32;
        });
        (*list).len = kept;
    }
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
