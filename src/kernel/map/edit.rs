//! Changes of maps. The contract is that of [`map`](super).
use super::*;
use crate::kernel::{MAX_LEN, node};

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
        let unique = !old.is_null();
        loop {
            let p = Header::alloc(h, Index::size(room));
            let new = Index::write(p, room, seed);
            if refill::<K>(new, list, width, unique) {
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
/// one, unless the caller says that all keys are different. False when the seed
/// is a bad one.
unsafe fn refill<K: Key>(index: *mut Index, list: *mut List, width: usize, unique: bool) -> bool {
    // SAFETY: by the contract.
    unsafe {
        let (all, len) = (*list, (*list).len as usize);
        let (mut kept, mut good) = (0, true);
        if unique {
            for i in 0..len {
                let q = (*key_at::<K>(all, width, i)).query();
                let hash = K::hash(q, Index::seed(index));
                good &= Index::add(index, Index::free(index, hash), hash, i);
            }
            return good;
        }
        for i in 0..len {
            let q = (*key_at::<K>(all, width, i)).query();
            let hash = K::hash(q, Index::seed(index));
            let is = |i| (*key_at::<K>(all, width, i)).is(q);
            match Index::find_or_free(index, hash, is) {
                Ok((old, _)) => move_entry(all, width, i, old),
                Err(free) => {
                    move_entry(all, width, i, kept);
                    good &= Index::add(index, free, hash, kept);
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
        let index = index(*list);
        // What the index has to know about a new entry.
        let mut new = None;
        if index.is_null() && (*list).len as usize <= SMALL {
            if let Some(i) = find_small::<K>(*list, width, q) {
                return ((*list).ptr.cast::<Entry<K, V>>().add(i), false);
            }
            if (*list).len as usize == SMALL {
                let index = prepare::<K>(h, list, width);
                let hash = K::hash(q, Index::seed(index));
                new = Some((index, Index::free(index, hash), hash));
            }
        } else {
            let index = prepare::<K>(h, list, width);
            let hash = K::hash(q, Index::seed(index));
            let is = |i| (*key_at::<K>(*list, width, i)).is(q);
            match Index::find_or_free(index, hash, is) {
                Ok((i, _)) => return ((*list).ptr.cast::<Entry<K, V>>().add(i), false),
                Err(free) => new = Some((index, free, hash)),
            }
        }
        let len = (*list).len as usize;
        if len == (*list).cap as usize {
            reserve_space(h, list, 1, width);
        }
        let entry = (*list).ptr.cast::<Entry<K, V>>().add(len);
        (&raw mut (*entry).key).write(K::store(h, q));
        (*list).len += 1;
        if let Some((index, free, hash)) = new {
            if !Index::add(index, free, hash, len) {
                // The value is not there yet, but no entry moves.
                rebuild_strong::<K>(h, list, width);
            }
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
        refill::<K>(new, list, width, true);
        (*head(*list)).index = AtomicPtr::new(new);
    }
}
/// Space for `extra` more entries. Does not touch the index.
#[inline(never)]
unsafe fn reserve_space(h: *mut Header, list: *mut List, extra: usize, width: usize) {
    // SAFETY: old entries are copied to space that is large enough.
    unsafe {
        let (len, cap) = ((*list).len as usize, (*list).cap as usize);
        let need = len.checked_add(extra).filter(|&n| n <= MAX_LEN);
        let new = need.map(|n| n.max((cap * 2).min(MAX_LEN)).max(4));
        let sizes = new.and_then(|n| {
            let bytes = n.checked_mul(width)?.checked_add(HEAD + SLACK)?;
            Some((n, up8(bytes - SLACK)))
        });
        let Some((new, bytes)) = sizes else {
            node::capacity_overflow()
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
    // SAFETY: by the contract.
    unsafe {
        let (place, new) = string_place::<K>(h, list, q);
        put(h, place, v);
        new
    }
}
/// The string of a key, for [`put`]. It is empty if the key is new.
#[inline(always)]
pub unsafe fn string_place<K: Key>(
    h: *mut Header,
    list: *mut List,
    q: K::Query<'_>,
) -> (*mut Str, bool) {
    // SAFETY: by the contract. An empty string is valid if `put` panics.
    unsafe {
        let (entry, new) = entry::<K, Str>(h, list, q);
        let place = &raw mut (*entry).value;
        if new {
            place.write(Str::EMPTY);
        }
        (place, new)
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
pub(in crate::kernel) unsafe fn contents(list: List, shape: Shape) -> usize {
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
            (*entry).value = node::new_node(h, t);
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
pub(in crate::kernel) unsafe fn copy_entries(h: *mut Header, list: *mut List, shape: Shape) {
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
pub(in crate::kernel) unsafe fn settle_small(list: *mut List, shape: Shape) {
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
