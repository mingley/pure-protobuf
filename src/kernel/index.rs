//! The index of a large map: from a hash to the position of an entry.
//!
//! Entries stay in one dense array. The index is an array of [`Chunk`]s, each
//! one cache line with twelve places, as in Facebook's F14. A place has a tag of
//! seven hash bits and the position of its entry. A search compares twelve tags
//! at once, so it hardly ever looks at a wrong entry and needs no unpredictable
//! branch.
//!
//! An entry whose chunk is full goes to another one. Every full chunk that it
//! passed counts it, and a search goes on only where that count is not zero.
//! Removal takes the counts back, so nothing marks removed places.
//!
//! # Hostile keys
//!
//! The hash is a folded multiplication with two random numbers of the process.
//! That is fast, but not made against an attacker. An entry that has to pass
//! [`PATIENCE`] full chunks is a sign of one, since chance gives that about once
//! in 10^9 entries. The map then changes to SipHash-1-3 with random keys, the
//! hash of the standard library, for the rest of its life.
//!
//! # Safety
//!
//! An index comes from [`Index::write`] and its memory is live. Positions belong
//! to the entries of its map.
use super::block::up8;
use std::hash::{BuildHasher, RandomState};
use std::ptr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

const PLACES: usize = 12;
/// Entries per chunk before the index grows.
const FILL: usize = 8;
/// Full chunks that a new entry may pass.
const PATIENCE: usize = 16;

#[repr(C, align(64))]
struct Chunk {
    /// Zero, or 128 and seven bits of the hash.
    tags: [u8; PLACES],
    unused: [u8; 3],
    /// Entries that passed here because it was full. Stays at 255.
    passed: u8,
    at: [u32; PLACES],
}
const _: () = assert!(size_of::<Chunk>() == 64);

#[repr(C)]
pub(super) struct Index {
    chunks: *mut Chunk,
    /// Entries that a later one with the same key replaced, a bit for each.
    /// Null when there are none.
    pub(super) hidden: *mut u64,
    pub(super) hidden_len: u32,
    /// Number of chunks less one.
    mask: u32,
    seed: Seed,
}
/// How keys are hashed.
#[derive(Clone, Copy)]
pub(super) struct Seed {
    a: u64,
    b: u64,
    /// Use SipHash.
    strong: bool,
}
impl Seed {
    #[inline]
    pub(super) fn fast() -> Seed {
        static A: AtomicU64 = AtomicU64::new(0);
        static B: AtomicU64 = AtomicU64::new(0);
        let (a, b) = (A.load(Ordering::Relaxed), B.load(Ordering::Relaxed));
        if a != 0 && b != 0 {
            return Seed {
                a,
                b,
                strong: false,
            };
        }
        // Threads that race here agree on the first value of each.
        let get = |place: &AtomicU64, n: u64| {
            let new = sip().hash_one(n) | 1;
            match place.compare_exchange(0, new, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => new,
                Err(old) => old,
            }
        };
        Seed {
            a: get(&A, 1),
            b: get(&B, 2),
            strong: false,
        }
    }
    #[inline(always)]
    pub(super) fn number(self, key: u64) -> u64 {
        if self.strong {
            return strong_number(key);
        }
        fold(key ^ self.a, self.b)
    }
    #[cfg(test)]
    pub(super) fn is_strong(self) -> bool {
        self.strong
    }
    /// The words before the last 16 bytes are mixed one pair at a time.
    #[inline(always)]
    pub(super) fn bytes(self, key: &[u8]) -> u64 {
        if self.strong {
            return strong_bytes(key);
        }
        let n = key.len();
        let p = key.as_ptr();
        // SAFETY: every read lies inside the first `n` bytes.
        unsafe {
            let r8 = |i: usize| p.add(i).cast::<u64>().read_unaligned();
            let r4 = |i: usize| p.add(i).cast::<u32>().read_unaligned() as u64;
            let mut h = self.b;
            let (x, y) = match n {
                8..=16 => (r8(0), r8(n - 8)),
                4..=7 => (r4(0), r4(n - 4)),
                1..=3 => {
                    let ends = (*p as u64) << 8 | *p.add(n - 1) as u64;
                    (ends, *p.add(n / 2) as u64)
                }
                0 => (0, 0),
                _ => {
                    let mut i = 0;
                    while i + 16 < n {
                        h = fold(r8(i) ^ self.a, r8(i + 8) ^ h);
                        i += 16;
                    }
                    (r8(n - 16), r8(n - 8))
                }
            };
            // The length keeps strings apart whose words are equal.
            fold(fold(x ^ self.a, y ^ h) ^ n as u64, self.b)
        }
    }
}
fn sip() -> &'static RandomState {
    static STATE: OnceLock<RandomState> = OnceLock::new();
    STATE.get_or_init(RandomState::new)
}
#[cold]
#[inline(never)]
fn strong_number(key: u64) -> u64 {
    sip().hash_one(key)
}
#[cold]
#[inline(never)]
fn strong_bytes(key: &[u8]) -> u64 {
    sip().hash_one(key)
}
#[inline(always)]
fn fold(a: u64, b: u64) -> u64 {
    let wide = a as u128 * b as u128;
    wide as u64 ^ (wide >> 64) as u64
}

#[inline(always)]
fn tag_of(hash: u64) -> u8 {
    (hash >> 57) as u8 | 128
}
/// The distance between chunks for one hash. Odd, so it reaches all of them.
#[inline(always)]
fn step_of(hash: u64) -> usize {
    (hash >> 57) as usize * 2 + 1
}

/// A bit for each of the twelve tags that equals `tag`.
#[inline(always)]
unsafe fn matches(c: *const Chunk, tag: u8) -> u32 {
    const ALL: u32 = (1 << PLACES) - 1;
    #[cfg(all(target_arch = "x86_64", not(miri)))]
    // SAFETY: a chunk starts with 16 initialized bytes. SSE2 is always there.
    unsafe {
        use core::arch::x86_64::{
            _mm_cmpeq_epi8, _mm_load_si128, _mm_movemask_epi8, _mm_set1_epi8,
        };
        let tags = _mm_load_si128(c.cast());
        _mm_movemask_epi8(_mm_cmpeq_epi8(tags, _mm_set1_epi8(tag as i8))) as u32 & ALL
    }
    #[cfg(not(all(target_arch = "x86_64", not(miri))))]
    // SAFETY: as above.
    unsafe {
        const LOW: u64 = 0x7f7f_7f7f_7f7f_7f7f;
        let half = |i: usize| {
            let word = u64::from_le(*c.cast::<u64>().add(i));
            let x = word ^ (tag as u64 * 0x0101_0101_0101_0101);
            // The top bit of each byte that is zero, and no other.
            let zero = !(((x & LOW) + LOW) | x | LOW);
            // Moves those bits together.
            ((zero >> 7).wrapping_mul(0x0102_0408_1020_4080) >> 56) as u32
        };
        (half(0) | half(1) << 8) & ALL
    }
}

/// Where an entry is in the index.
#[derive(Clone, Copy)]
pub(super) struct Place {
    chunk: *mut Chunk,
    i: usize,
}
impl Place {
    #[inline(always)]
    pub(super) unsafe fn set(self, at: usize) {
        // SAFETY: `i` is below twelve.
        unsafe {
            (&raw mut (*self.chunk).at)
                .cast::<u32>()
                .add(self.i)
                .write(at as u32)
        }
    }
}

/// A place for a new entry, and how many full chunks come before it.
#[derive(Clone, Copy)]
pub(super) struct Free {
    place: Place,
    passed: usize,
}
impl Free {
    #[inline(always)]
    unsafe fn in_chunk(chunk: *mut Chunk, passed: usize) -> Option<Free> {
        // SAFETY: the chunk is live.
        let free = unsafe { matches(chunk, 0) };
        let i = free.trailing_zeros() as usize;
        let place = Place { chunk, i };
        (free != 0).then_some(Free { place, passed })
    }
}

impl Index {
    fn chunks_for(entries: usize) -> usize {
        entries.div_ceil(FILL).max(1).next_power_of_two()
    }
    /// Bytes that [`write`](Self::write) needs.
    pub(super) fn size(entries: usize) -> usize {
        // Memory is aligned to eight bytes.
        up8(size_of::<Index>()) + Self::chunks_for(entries) * size_of::<Chunk>() + 56
    }
    /// An index without entries, with space for that many. `seed` stays the same
    /// when a map gets a larger index.
    pub(super) unsafe fn write(p: *mut u8, entries: usize, seed: Seed) -> *mut Index {
        // SAFETY: the caller has `size(entries)` bytes at `p`.
        unsafe {
            let index = p.cast::<Index>();
            let first = p.add(up8(size_of::<Index>()));
            let chunks = first.add(first.addr().wrapping_neg() & 63).cast::<Chunk>();
            let count = Self::chunks_for(entries);
            chunks.write_bytes(0, count);
            index.write(Index {
                chunks,
                hidden: ptr::null_mut(),
                hidden_len: 0,
                mask: (count - 1) as u32,
                seed,
            });
            index
        }
    }
    /// A copy at `p`, which has space for as many entries.
    pub(super) unsafe fn copy_to(this: *const Index, p: *mut u8) -> *mut Index {
        // SAFETY: both have the same number of chunks.
        unsafe {
            let count = (*this).mask as usize + 1;
            let first = p.add(up8(size_of::<Index>()));
            let chunks = first.add(first.addr().wrapping_neg() & 63).cast::<Chunk>();
            chunks.copy_from_nonoverlapping((*this).chunks, count);
            let index = p.cast::<Index>();
            index.write(ptr::read(this));
            (*index).chunks = chunks;
            index
        }
    }
    /// Removes all entries.
    pub(super) unsafe fn clear(this: *mut Index) {
        // SAFETY: all chunks are owned.
        unsafe { (*this).chunks.write_bytes(0, (*this).mask as usize + 1) }
    }
    /// Entries that fit.
    #[inline(always)]
    pub(super) unsafe fn room(this: *const Index) -> usize {
        // SAFETY: the index is live.
        unsafe { ((*this).mask as usize + 1) * FILL }
    }
    pub(super) unsafe fn bytes(this: *const Index) -> usize {
        // SAFETY: as above.
        unsafe { Self::size(Self::room(this)) + ((*this).hidden_len as usize).div_ceil(64) * 8 }
    }
    #[inline(always)]
    pub(super) unsafe fn seed(this: *const Index) -> Seed {
        // SAFETY: as above.
        unsafe { (*this).seed }
    }

    /// The entry with this hash that `is` accepts: its position and place.
    #[inline(always)]
    pub(super) unsafe fn find(
        this: *const Index,
        hash: u64,
        mut is: impl FnMut(usize) -> bool,
    ) -> Option<(usize, Place)> {
        // SAFETY: the mask keeps `i` inside the array. A place with a tag is set.
        unsafe {
            let (chunks, mask) = ((*this).chunks, (*this).mask as usize);
            let mut i = hash as usize;
            // Every entry that passed here is somewhere, so this ends. The bound
            // is for a full counter, which stays when its entries are gone.
            for _ in 0..=mask {
                let chunk = chunks.add(i & mask);
                let mut hits = matches(chunk, tag_of(hash));
                while hits != 0 {
                    let i = hits.trailing_zeros() as usize;
                    let at = *(&raw const (*chunk).at).cast::<u32>().add(i) as usize;
                    if is(at) {
                        return Some((at, Place { chunk, i }));
                    }
                    hits &= hits - 1;
                }
                if (*chunk).passed == 0 {
                    return None;
                }
                i = i.wrapping_add(step_of(hash));
            }
            None
        }
    }
    /// Like [`find`](Self::find), and says where a new entry goes.
    #[inline(always)]
    pub(super) unsafe fn find_or_free(
        this: *const Index,
        hash: u64,
        mut is: impl FnMut(usize) -> bool,
    ) -> Result<(usize, Place), Free> {
        // SAFETY: as in `find`.
        unsafe {
            let (chunks, mask) = ((*this).chunks, (*this).mask as usize);
            let mut i = hash as usize;
            let mut free = None;
            for passed in 0..=mask {
                let chunk = chunks.add(i & mask);
                let mut hits = matches(chunk, tag_of(hash));
                while hits != 0 {
                    let i = hits.trailing_zeros() as usize;
                    let at = *(&raw const (*chunk).at).cast::<u32>().add(i) as usize;
                    if is(at) {
                        return Ok((at, Place { chunk, i }));
                    }
                    hits &= hits - 1;
                }
                if free.is_none() {
                    free = Free::in_chunk(chunk, passed);
                }
                if let (0, Some(free)) = ((*chunk).passed, free) {
                    return Err(free);
                }
                i = i.wrapping_add(step_of(hash));
            }
            Err(free.unwrap_or_else(|| Self::free(this, hash)))
        }
    }
    /// Where an entry with this hash goes.
    #[inline(always)]
    pub(super) unsafe fn free(this: *const Index, hash: u64) -> Free {
        // SAFETY: as in `find`. Some chunk has a free place.
        unsafe {
            let (chunks, mask) = ((*this).chunks, (*this).mask as usize);
            let mut i = hash as usize;
            let mut passed = 0;
            loop {
                if let Some(free) = Free::in_chunk(chunks.add(i & mask), passed) {
                    return free;
                }
                passed += 1;
                i = i.wrapping_add(step_of(hash));
            }
        }
    }
    /// Adds an entry. The caller checked that there is room, and that the key is
    /// new. False when the entry had to go suspiciously far. It is added anyway.
    #[inline(always)]
    pub(super) unsafe fn add(this: *mut Index, free: Free, hash: u64, at: usize) -> bool {
        // SAFETY: as in `find`.
        unsafe {
            if free.passed != 0 {
                let (chunks, mask) = ((*this).chunks, (*this).mask as usize);
                let mut i = hash as usize;
                for _ in 0..free.passed {
                    let chunk = chunks.add(i & mask);
                    (*chunk).passed = (*chunk).passed.saturating_add(1);
                    i = i.wrapping_add(step_of(hash));
                }
            }
            let Place { chunk, i } = free.place;
            (&raw mut (*chunk).tags)
                .cast::<u8>()
                .add(i)
                .write(tag_of(hash));
            free.place.set(at);
            free.passed < PATIENCE || (*this).seed.strong
        }
    }
    /// Removes the entry at `place`, which has this hash.
    #[inline(always)]
    pub(super) unsafe fn remove(this: *mut Index, hash: u64, place: Place) {
        // SAFETY: the entry passed all chunks before that of its place.
        unsafe {
            let (chunks, mask) = ((*this).chunks, (*this).mask as usize);
            (&raw mut (*place.chunk).tags)
                .cast::<u8>()
                .add(place.i)
                .write(0);
            let mut i = hash as usize;
            loop {
                let chunk = chunks.add(i & mask);
                if chunk == place.chunk {
                    return;
                }
                if (*chunk).passed != 255 {
                    (*chunk).passed -= 1;
                }
                i = i.wrapping_add(step_of(hash));
            }
        }
    }
    /// The place of the entry at position `at`, which has this hash.
    #[inline(always)]
    pub(super) unsafe fn place_of(this: *const Index, hash: u64, at: usize) -> Option<Place> {
        // SAFETY: by the contract.
        unsafe { Self::find(this, hash, |i| i == at).map(|found| found.1) }
    }
    /// The seed for a map that has met bad luck or an attacker.
    pub(super) fn strong() -> Seed {
        Seed {
            a: 0,
            b: 0,
            strong: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::tests::Rng;

    /// Memory for an index that is freed with it.
    fn space(entries: usize) -> Vec<u64> {
        vec![0; Index::size(entries).div_ceil(8)]
    }

    #[test]
    fn finds_what_was_added_and_not_removed() {
        let mut rng = Rng(7);
        // A few hashes only, so that chunks overflow.
        for hashes in [1, 3, 100, usize::MAX] {
            let entries = if cfg!(miri) { 60 } else { 2000 };
            let mut memory = space(entries);
            let mut all: Vec<(u64, usize)> = Vec::new();
            // SAFETY: the memory is large enough and outlives the index.
            unsafe {
                let index = Index::write(memory.as_mut_ptr().cast(), entries, Seed::fast());
                assert!(Index::room(index) >= entries);
                for at in 0..entries * 3 {
                    if all.len() < entries && !rng.one_in(3) {
                        let hash = Seed::fast().number(rng.below(hashes) as u64);
                        Index::add(index, Index::free(index, hash), hash, at);
                        all.push((hash, at));
                    } else if !all.is_empty() {
                        let (hash, at) = all.swap_remove(rng.below(all.len()));
                        let place = Index::place_of(index, hash, at).unwrap();
                        Index::remove(index, hash, place);
                        assert!(Index::place_of(index, hash, at).is_none());
                    }
                }
                for (hash, at) in all {
                    assert!(Index::place_of(index, hash, at).is_some());
                }
            }
        }
    }

    #[test]
    fn hashes_differ_by_length_and_byte() {
        let seed = Seed::fast();
        let mut seen = std::collections::HashSet::new();
        for n in 0..80 {
            assert!(seen.insert(seed.bytes(&vec![0; n])));
            for i in 0..n {
                let mut key = vec![0; n];
                key[i] = 1;
                assert!(seen.insert(seed.bytes(&key)), "{n} {i}");
            }
        }
    }
}
