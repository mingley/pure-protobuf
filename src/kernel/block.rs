//! Memory of one message.
//!
//! A message that was built is one pointer to its first block:
//!
//! ```text
//! [ Header | root node | bump space ... | copied input | SLACK ]
//! ```
//!
//! Children, lists and changed strings go into the bump space. Later chunks
//! are linked behind the header. The input sits at the end, so the bytes after
//! it also serve as the unused end of the bump space.
//!
//! Readers of a shared message can add a chunk too, for something that they
//! computed: see `Header::attach`. Such chunks go behind the first block.
//!
//! Joining the memory of a child to its parent links two chains. No bytes
//! move, so the child keeps its address and its input.
//!
//! # Safety
//!
//! All functions take a live header. Those that change anything need its only
//! owner: a count of one, and no other access during the call.
use super::node::Node;
use std::alloc::Layout;
use std::cell::Cell;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicPtr, AtomicU16, AtomicU32, Ordering};

/// Readable bytes after every string and at the end of every chunk, so that
/// short copies need no branch on the length.
pub const SLACK: usize = 32;
/// Largest chunk for more than one value.
const MAX_CHUNK: usize = 64 << 10;
const MIN_CHUNK: usize = 256;
/// Most space that a first block reserves on the word of earlier messages.
const MAX_ROOM: usize = 64 << 10;
const ALIGN: usize = 8;
/// Marks a chunk that owns foreign input. Sizes are multiples of eight.
const OWNER: usize = 1;
/// Set beside `OWNER` for the memory of another message.
const MESSAGE: usize = 4;
/// Marks a first block when changes needed more space than it had.
const GREW: usize = 2;

/// Origin of a message whose input stays with its owner.
const PINNED: u32 = u32::MAX;

#[repr(C)]
pub struct Header {
    next: *mut Header,
    /// Bytes of this chunk.
    size: usize,
    // Later chunks have only the two fields above.
    pub(super) cur: *mut u8,
    pub(super) end: *mut u8,
    /// Newest chunk. The first block comes last, before attached chunks.
    newest: *mut Header,
    refs: AtomicU32,
    /// 0: built by setters. `PINNED`, or the length of the copied input.
    input: u32,
    /// Bytes in all chunks, in units of eight. Readers may add to it.
    held: AtomicU32,
    /// Bytes known to be garbage, in the same units.
    dead: u32,
}
pub const HEADER: usize = size_of::<Header>().next_multiple_of(ALIGN);
/// What a later chunk needs of a header.
const LINK: usize = (2 * size_of::<usize>()).next_multiple_of(ALIGN);

/// Input that a message keeps alive. Lives in the first block.
#[repr(C)]
struct Owner {
    next: *mut Header,
    size: usize,
    data: *mut u8,
    release: unsafe fn(*mut u8),
}

#[inline(always)]
pub const fn up8(n: usize) -> usize {
    (n + 7) & !7
}
#[inline(always)]
fn units(bytes: usize) -> u32 {
    u32::try_from(bytes / 8).unwrap_or(u32::MAX)
}

/// Null when the system has no such memory.
#[inline]
fn allocate(size: usize) -> *mut u8 {
    match Layout::from_size_align(size, ALIGN) {
        // SAFETY: every chunk has a header, so the size is not zero.
        Ok(layout) => unsafe { std::alloc::alloc(layout) },
        Err(_) => ptr::null_mut(),
    }
}
/// For setters, which cannot report a failure.
#[cold]
#[inline(never)]
pub(super) fn out_of_memory(size: usize) -> ! {
    std::alloc::handle_alloc_error(
        Layout::from_size_align(size, ALIGN).unwrap_or(Layout::new::<Header>()),
    )
}

/// Copies `n` bytes with few branches and never touches others.
///
/// # Safety
/// The ranges are valid and do not overlap.
#[inline(always)]
pub unsafe fn copy_exact(from: *const u8, to: *mut u8, n: usize) {
    type Two<T> = [std::mem::MaybeUninit<T>; 1];
    // SAFETY: both loads and both stores lie inside the first `n` bytes.
    unsafe {
        macro_rules! ends {
            ($t:ty) => {{
                let k = size_of::<$t>();
                let a = from.cast::<Two<$t>>().read_unaligned();
                let b = from.add(n - k).cast::<Two<$t>>().read_unaligned();
                to.cast::<Two<$t>>().write_unaligned(a);
                to.add(n - k).cast::<Two<$t>>().write_unaligned(b);
            }};
        }
        match n {
            33.. => ptr::copy_nonoverlapping(from, to, n),
            16..=32 => ends!([u64; 2]),
            8..=15 => ends!(u64),
            4..=7 => ends!(u32),
            2..=3 => ends!(u16),
            1 => *to = *from,
            0 => {}
        }
    }
}

impl Header {
    /// A block with space for a root of `size` bytes, `input` bytes of input
    /// and `room` more. The root and the input are not initialized. Zeroes
    /// follow the input. Null when out of memory.
    #[inline(always)]
    pub unsafe fn block(size: usize, input: usize, room: usize) -> *mut Header {
        // SAFETY: by the contract.
        unsafe { Self::block_and_end(size, input, room).0 }
    }
    /// The same, with the end of the bump space, where the input starts.
    #[inline(always)]
    pub(super) unsafe fn block_and_end(
        size: usize,
        input: usize,
        room: usize,
    ) -> (*mut Header, *mut u8) {
        debug_assert!(size % ALIGN == 0 && input <= super::MAX_LEN);
        let fixed = HEADER + size;
        // Sizes of 8 modulo 16 are what glibc serves without waste.
        let Some(total) = (fixed + room + SLACK).checked_add(input) else {
            return (ptr::null_mut(), ptr::null_mut());
        };
        let bytes = ((total + 7) & !15) + 8;
        let p = allocate(bytes);
        if p.is_null() {
            return (ptr::null_mut(), p);
        }
        // SAFETY: the block has `bytes` bytes, and `fixed + input + SLACK` fit.
        unsafe { Self::place(p, bytes, size, input) }
    }
    /// Makes a block of `bytes` bytes at `p`, for `block_and_end` and for a
    /// block that is not on the heap. That one needs `free_later`.
    #[inline(always)]
    pub(super) unsafe fn place(
        p: *mut u8,
        bytes: usize,
        size: usize,
        input: usize,
    ) -> (*mut Header, *mut u8) {
        // SAFETY: by the contract, all of it fits.
        unsafe {
            let fixed = HEADER + size;
            let h = p.cast::<Header>();
            let end = p.add(bytes - SLACK - input);
            h.write(Header {
                next: ptr::null_mut(),
                size: bytes,
                cur: p.add(fixed),
                end,
                newest: h,
                refs: AtomicU32::new(1),
                input: input as u32,
                held: AtomicU32::new(units(bytes)),
                dead: 0,
            });
            if input != 0 {
                p.add(bytes - SLACK).write_bytes(0, SLACK);
            }
            #[cfg(any(test, fuzzing))]
            if input == 0 {
                p.add(bytes - SLACK).write_bytes(scatter::MARK, SLACK);
            }
            (h, end)
        }
    }

    #[inline(always)]
    pub unsafe fn root(h: *mut Header) -> *mut Node {
        // SAFETY: a root follows every header.
        unsafe { h.cast::<u8>().add(HEADER).cast() }
    }

    /// Where the copied input starts. Its length is `input_len`.
    #[inline(always)]
    pub unsafe fn input(h: *mut Header) -> *mut u8 {
        // SAFETY: `block` laid it out like this.
        unsafe {
            h.cast::<u8>()
                .add(Self::first(h) - SLACK - Self::input_len(h))
        }
    }
    /// Bytes of the first block.
    #[inline(always)]
    unsafe fn first(h: *const Header) -> usize {
        // SAFETY: the header is live.
        unsafe { (*h).size & !GREW }
    }
    #[inline(always)]
    pub unsafe fn input_len(h: *const Header) -> usize {
        // SAFETY: the header is live.
        match unsafe { (*h).input } {
            PINNED => 0,
            n => n as usize,
        }
    }

    /// `n` bytes, aligned to eight.
    #[inline(always)]
    pub unsafe fn alloc(h: *mut Header, n: usize) -> *mut u8 {
        // SAFETY: the caller is the only owner. `cur` never passes `end`.
        unsafe {
            let n = up8(n);
            let p = (*h).cur;
            if (*h).end.addr() - p.addr() >= n {
                (*h).cur = p.add(n);
                return p;
            }
            (*h).size |= GREW;
            let p = Self::grow(h, n, usize::MAX);
            if p.is_null() {
                out_of_memory(n);
            }
            p
        }
    }

    /// Space for `n` bytes from a new chunk. The message may hold up to `limit`
    /// bytes. Null when that is too small, or when the system is out of memory.
    #[cold]
    #[inline(never)]
    pub unsafe fn grow(h: *mut Header, n: usize, limit: usize) -> *mut u8 {
        // SAFETY: the chunk is fresh and has the size that is recorded.
        unsafe {
            // Half of what the message holds, so that at most a third is idle.
            let want = (Self::held_units(h) as usize * 4).clamp(MIN_CHUNK, MAX_CHUNK) & !7;
            // A large value gets its own chunk. Bumping goes on in the present one.
            let own = n > want / 2 || scatter::on();
            let size = if own {
                n.saturating_add(LINK + SLACK)
            } else {
                want
            };
            if limit != usize::MAX && size > limit.saturating_sub(Self::held(h)) {
                return ptr::null_mut();
            }
            let c = allocate(size);
            if c.is_null() {
                return c;
            }
            let chunk = c.cast::<Header>();
            (&raw mut (*chunk).size).write(size);
            (&raw mut (*chunk).next).write((*h).newest);
            (*h).newest = chunk;
            Self::hold(h, units(size));
            let p = c.add(LINK);
            #[cfg(any(test, fuzzing))]
            c.add(size - SLACK).write_bytes(scatter::MARK, SLACK);
            if !own {
                Self::waste(h, (*h).end.addr() - (*h).cur.addr());
                (*h).cur = p.add(n);
                (*h).end = c.add(size - SLACK);
            }
            p
        }
    }

    /// Moves all chunks of `donor` to `h` in constant time. Nodes, strings and
    /// input of the donor keep their addresses. Both have a single owner.
    #[inline]
    pub unsafe fn adopt(h: *mut Header, donor: *mut Header) {
        // SAFETY: both chains are owned.
        unsafe {
            debug_assert!(!ptr::eq(h, donor) && Self::unique(h) && Self::unique(donor));
            // Attached chunks follow the first block.
            let mut tail = donor;
            while !(*tail).next.is_null() {
                tail = (*tail).next;
            }
            (*tail).next = (*h).newest;
            (*h).newest = (*donor).newest;
            Self::hold(h, Self::held_units(donor));
            // Bumping goes on in one of the two. The rest of the other is lost.
            let left = |x: *mut Header| (*x).end.addr() - (*x).cur.addr();
            let (ours, theirs) = (left(h), left(donor));
            let lost = units(ours.min(theirs) + HEADER + SLACK);
            (*h).dead = (*h).dead.saturating_add((*donor).dead).saturating_add(lost);
            if theirs > ours {
                (*h).cur = (*donor).cur;
                (*h).end = (*donor).end;
            }
        }
    }

    /// Keeps input until the message is freed. It is stored in the first block,
    /// so call this right after `block` with room for it.
    pub unsafe fn keep<T: Send + Sync + 'static>(h: *mut Header, value: T) -> *mut T {
        // SAFETY: the caller left the space.
        unsafe {
            debug_assert!((*h).end.addr() - (*h).cur.addr() >= Self::keep_size::<T>());
            (*h).input = PINNED;
            Self::own(h, value, OWNER, 0)
        }
    }
    /// Keeps a buffer that a program gave away. Its `capacity` bytes count as
    /// memory of the message, which may write to them.
    pub unsafe fn keep_buffer(h: *mut Header, buffer: Vec<u8>) -> *mut u8 {
        let capacity = buffer.capacity();
        // SAFETY: by the contract. Moving a vector does not move its bytes.
        unsafe { (*Self::own(h, buffer, OWNER, capacity)).as_mut_ptr() }
    }
    /// Keeps the memory of another message, which has `held` bytes.
    pub(super) unsafe fn keep_message<T: Send + Sync + 'static>(
        h: *mut Header,
        value: T,
        held: usize,
    ) {
        // SAFETY: by the contract.
        unsafe { Self::own(h, value, OWNER | MESSAGE, held) };
    }
    /// Whether [`keep_message`](Self::keep_message) was used, or could have been:
    /// of many chunks only the newest are looked at.
    pub(super) unsafe fn may_keep_message(h: *const Header) -> bool {
        // SAFETY: the caller is the only owner, so the chain does not change.
        unsafe {
            let mut c: *const Header = (*h).newest;
            for _ in 0..64 {
                if c.is_null() {
                    return false;
                }
                if (*c).size & MESSAGE != 0 {
                    break;
                }
                c = (*c).next;
            }
            true
        }
    }
    /// Whether the message keeps its input instead of a copy.
    pub(super) unsafe fn is_pinned(h: *const Header) -> bool {
        // SAFETY: the header is live.
        unsafe { (*h).input == PINNED }
    }
    #[inline]
    unsafe fn own<T: Send + Sync + 'static>(
        h: *mut Header,
        value: T,
        kind: usize,
        bytes: usize,
    ) -> *mut T {
        unsafe fn release<T>(p: *mut u8) {
            // SAFETY: `keep` stored a `T` here. It is dropped once.
            unsafe { p.cast::<T>().drop_in_place() }
        }
        const { assert!(align_of::<T>() <= ALIGN) };
        // SAFETY: the record goes in front of the chunk that it is in, so it is
        // still there when the chain gets to it. Joining keeps the order.
        unsafe {
            let at = Self::alloc(h, size_of::<Owner>()).cast::<Owner>();
            let data = Self::alloc(h, size_of::<T>()).cast::<T>();
            data.write(value);
            at.write(Owner {
                next: (*h).newest,
                size: kind,
                data: data.cast(),
                release: release::<T>,
            });
            (*h).newest = at.cast();
            Self::hold(h, units(bytes));
            data
        }
    }
    pub const fn keep_size<T>() -> usize {
        up8(size_of::<Owner>()) + up8(size_of::<T>())
    }

    /// Frees every chunk.
    #[inline]
    pub unsafe fn free(h: *mut Header) {
        // SAFETY: the caller gives up the only owner. Each chunk is read before
        // it goes. An owner record comes before the chunk that it is in.
        unsafe {
            let mut c = (*h).newest;
            while !c.is_null() {
                let (next, size) = ((*c).next, (*c).size);
                if size & OWNER != 0 {
                    let owner = c.cast::<Owner>();
                    ((*owner).release)((*owner).data);
                } else {
                    let layout = Layout::from_size_align_unchecked(size & !GREW, ALIGN);
                    #[cfg(any(test, fuzzing))]
                    scatter::check(c.cast(), size & !GREW);
                    std::alloc::dealloc(c.cast(), layout);
                }
                c = next;
            }
        }
    }

    /// Frees all chunks but the first block, which the caller placed.
    #[inline(always)]
    pub(super) unsafe fn free_later(h: *mut Header) {
        // SAFETY: as for `free`. Nothing was attached or kept here.
        unsafe {
            let mut c = (*h).newest;
            while !ptr::eq(c, h) {
                let (next, size) = ((*c).next, (*c).size);
                std::alloc::dealloc(c.cast(), Layout::from_size_align_unchecked(size, ALIGN));
                c = next;
            }
        }
    }

    #[inline(always)]
    pub unsafe fn unique(h: *const Header) -> bool {
        // SAFETY: the header is live. Acquire pairs with the release in `leave`.
        unsafe { (*h).refs.load(Ordering::Acquire) == 1 }
    }
    #[inline(always)]
    pub unsafe fn share(h: *const Header) {
        // SAFETY: the header is live.
        if unsafe { (*h).refs.fetch_add(1, Ordering::Relaxed) } > u32::MAX / 2 {
            std::process::abort();
        }
    }
    /// True when the caller was the last owner.
    #[inline(always)]
    pub unsafe fn leave(h: *const Header) -> bool {
        // SAFETY: the header is live until the count reaches zero.
        unsafe { Self::unique(h) || (*h).refs.fetch_sub(1, Ordering::AcqRel) == 1 }
    }

    /// Bytes of all chunks. Pinned input is not included.
    pub unsafe fn held(h: *const Header) -> usize {
        // SAFETY: the header is live.
        unsafe { Self::held_units(h) as usize * 8 }
    }
    #[inline(always)]
    unsafe fn held_units(h: *const Header) -> u32 {
        // SAFETY: the header is live.
        unsafe { (*h).held.load(Ordering::Relaxed) }
    }
    #[inline(always)]
    unsafe fn hold(h: *const Header, more: u32) {
        // SAFETY: the header is live. A reader that adds at the same time can
        // get lost here. The number is only used for decisions about space.
        unsafe {
            let held = Self::held_units(h).saturating_add(more);
            (*h).held.store(held, Ordering::Relaxed);
        }
    }

    /// `n` bytes for [`attach`](Self::attach) or [`detach`](Self::detach).
    /// Null when out of memory.
    pub(super) unsafe fn loose(n: usize) -> *mut u8 {
        let size = up8(n).saturating_add(LINK + SLACK);
        let c = allocate(size);
        if c.is_null() {
            return c;
        }
        // SAFETY: the chunk is fresh.
        unsafe {
            (&raw mut (*c.cast::<Header>()).size).write(size);
            #[cfg(any(test, fuzzing))]
            c.add(size - SLACK).write_bytes(scatter::MARK, SLACK);
            c.add(LINK)
        }
    }
    /// Frees what `loose` returned.
    pub(super) unsafe fn detach(p: *mut u8) {
        // SAFETY: `loose` recorded the size.
        unsafe {
            let c = p.sub(LINK);
            let layout = Layout::from_size_align_unchecked((*c.cast::<Header>()).size, ALIGN);
            std::alloc::dealloc(c, layout);
        }
    }
    /// Gives what `loose` returned to the message, to be freed with it. Works
    /// while others read the message. `home` is its header, or was that of a
    /// message which was joined to it: only the link is used.
    pub(super) unsafe fn attach(home: *mut Header, p: *mut u8) {
        // SAFETY: first blocks live as long as the message. While it is shared,
        // their links change only here.
        unsafe {
            let c = p.sub(LINK).cast::<Header>();
            let link = AtomicPtr::from_ptr(&raw mut (*home).next);
            let mut next = link.load(Ordering::Relaxed);
            loop {
                (&raw mut (*c).next).write(next);
                match link.compare_exchange_weak(next, c, Ordering::Release, Ordering::Relaxed) {
                    Ok(_) => break,
                    Err(now) => next = now,
                }
            }
            Self::hold(home, units((*c).size));
        }
    }
    /// Notes `n` bytes that nothing points to any more.
    #[inline(always)]
    pub unsafe fn waste(h: *mut Header, n: usize) {
        // SAFETY: the caller is the only owner.
        unsafe { (*h).dead = (*h).dead.saturating_add(units(up8(n))) }
    }
    /// Bytes after the root, the header and the input that hold something.
    pub(super) unsafe fn used(h: *const Header, root: usize) -> usize {
        // SAFETY: the header is live.
        unsafe {
            let fixed = HEADER + root + Self::input_len(h) + SLACK;
            let unused = (*h).end.addr() - (*h).cur.addr() + (*h).dead as usize * 8;
            Self::held(h).saturating_sub(fixed + unused)
        }
    }
    /// Whether copying the message would free more than half of its memory.
    #[inline(always)]
    pub unsafe fn wasteful(h: *const Header) -> bool {
        // SAFETY: the header is live.
        unsafe { (*h).dead > 512 && (*h).dead > Self::held_units(h) / 2 }
    }
}

/// Gives every value a chunk of its own, so that Miri and the address sanitizer
/// see accesses that leave a value but not its chunk. Only for tests.
pub(super) mod scatter {
    #[cfg(any(test, fuzzing))]
    thread_local! {
        static ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    /// What [`SLACK`](super::SLACK) holds, or zeroes after input. It may be read,
    /// but never written.
    #[cfg(any(test, fuzzing))]
    pub(super) const MARK: u8 = 0xa5;

    #[cfg(any(test, fuzzing))]
    pub(in super::super) fn set(on: bool) {
        ON.set(on);
    }
    #[inline(always)]
    pub(in super::super) fn on() -> bool {
        #[cfg(any(test, fuzzing))]
        return ON.get();
        #[cfg(not(any(test, fuzzing)))]
        false
    }
    /// # Safety
    /// `c` is a chunk of `size` bytes.
    #[cfg(any(test, fuzzing))]
    pub(super) unsafe fn check(c: *const u8, size: usize) {
        // SAFETY: the slack was initialized when the chunk was made.
        let end = unsafe { std::slice::from_raw_parts(c.add(size - super::SLACK), super::SLACK) };
        let first = end[0];
        let same = end.iter().all(|&b| b == first);
        assert!(
            same && (first == MARK || first == 0),
            "written after a chunk"
        );
    }
}

/// How much space messages of one type used after the root and the input.
///
/// Parsed messages are grouped by the size of the input, since a small one
/// needs less. A value grows when a message needed a second chunk. It shrinks
/// by up to a quarter if that is right for one in 16 messages with unused space.
/// Messages that fit only read it.
///
/// They also say whether programs look at tiny messages of this type, see
/// [`owned`](super::owned).
pub struct Hints {
    parsed: [AtomicU16; BUCKETS],
    built: AtomicU16,
    /// From 0, when tiny messages go away unread, to `MOST_READ`.
    read: AtomicU16,
}
const MOST_READ: u16 = 8;
const BUCKETS: usize = 31;
/// Hints count in units of 16 bytes.
const UNIT: usize = 16;
/// Unused space that is not worth learning from.
const FINE: usize = 128;

thread_local! {
    // Has no destructor, so it works at any time and leaves nothing behind.
    static TICKS: Cell<u8> = const { Cell::new(0) };
    // From 0 the first draw of each thread would be a hit.
    static DRAWS: Cell<u32> = const { Cell::new(1) };
}

impl Hints {
    #[expect(
        clippy::new_without_default,
        reason = "a const constructor for statics"
    )]
    pub const fn new() -> Self {
        Hints {
            parsed: [const { AtomicU16::new(0) }; BUCKETS],
            built: AtomicU16::new(0),
            read: AtomicU16::new(0),
        }
    }
    #[cfg(any(test, fuzzing))]
    pub(super) fn set_read(&self, read: u16) {
        self.read.store(read, Ordering::Relaxed);
    }
    /// Whether most tiny messages of this type are read.
    #[inline(always)]
    pub(super) fn is_read(&self) -> bool {
        self.read.load(Ordering::Relaxed) > MOST_READ / 2
    }
    /// Whether to build a tiny message at once. Of a type that is read, a few
    /// still are not, to learn when that changes.
    #[inline(always)]
    pub(super) fn build_at_once(&self) -> bool {
        self.is_read() && !is_drawn(256)
    }
    /// Whether to build a tiny message when it is cloned. That helps if the
    /// clones are read. If not, the others teach that. A message that stays
    /// around for more clones is built soon, and so only once.
    #[inline(always)]
    pub(super) fn build_to_share(&self) -> bool {
        let read = self.read.load(Ordering::Relaxed);
        read > 0 && is_drawn(if read > MOST_READ / 2 { 2 } else { 16 })
    }
    /// Notes what happened to a message that was not built at once. Of a type
    /// that is not read only some count, so that threads seldom write to the
    /// same place. Of the others such messages are rare.
    #[inline(always)]
    pub(super) fn learn_read(&self, read: bool) {
        let now = self.read.load(Ordering::Relaxed);
        let end = if read { MOST_READ } else { 0 };
        if now != end && (now > MOST_READ / 2 || is_drawn(4)) {
            let next = if read { now + 1 } else { now - 1 };
            self.read.store(next, Ordering::Relaxed);
        }
    }
    #[inline(always)]
    fn parsed(&self, input: usize) -> &AtomicU16 {
        debug_assert!(input <= super::MAX_LEN);
        // SAFETY: input has at most `MAX_LEN` bytes, which is less than 1 << 31.
        unsafe {
            std::hint::assert_unchecked(input < 1 << BUCKETS);
            self.parsed.get_unchecked((input | 1).ilog2() as usize)
        }
    }
    /// Space to reserve for a message parsed from `input` bytes.
    #[inline(always)]
    pub fn parse_room(&self, input: usize) -> usize {
        match self.parsed(input).load(Ordering::Relaxed) {
            _ if scatter::on() => 0,
            0 => (input * 2).clamp(64, 4096),
            n => n as usize * UNIT,
        }
    }
    /// Space to reserve for a new message.
    #[inline(always)]
    pub fn build_room(&self) -> usize {
        match self.built.load(Ordering::Relaxed) {
            _ if scatter::on() => 0,
            0 => 64,
            n => n as usize * UNIT,
        }
    }
    /// Call when a parse of `input` bytes ends. `size` is that of the root.
    #[inline(always)]
    pub unsafe fn learn_parse(&self, h: *mut Header, size: usize, input: usize) {
        // SAFETY: the header is live and has a single owner. No chunks have
        // been joined yet, so more held bytes than the block mean growth.
        unsafe {
            let left = (*h).end.addr() - (*h).cur.addr();
            let first = Header::first(h);
            // An owner record also comes before the first block.
            let grown = !ptr::eq((*h).newest, h) && Header::held(h) != first;
            let hint = self.parsed(input);
            let learns = || is_turn() || hint.load(Ordering::Relaxed) == 0;
            if grown || left > FINE && learns() {
                let room = first - HEADER - size - Header::input_len(h) - SLACK;
                let used = (Header::held(h) - first + room).saturating_sub(left);
                learn(hint, room, used, grown);
            }
        }
    }
    /// Call before a message is freed or joined to another one.
    #[inline(always)]
    pub unsafe fn learn_build(&self, h: *mut Header, size: usize) {
        // SAFETY: as above, but joined children may have brought chunks.
        unsafe {
            let left = (*h).end.addr().wrapping_sub((*h).cur.addr());
            let learns = || is_turn() || self.built.load(Ordering::Relaxed) == 0;
            if (*h).size & GREW != 0 || (*h).input == 0 && left > FINE && learns() {
                self.learn_changes(h, size, left);
            }
        }
    }
    #[cold]
    #[inline(never)]
    unsafe fn learn_changes(&self, h: *mut Header, size: usize, left: usize) {
        // SAFETY: as above.
        unsafe {
            let input = Header::input_len(h);
            let room = Header::first(h) - HEADER - size - input - SLACK;
            let hint = match (*h).input {
                0 => &self.built,
                PINNED => return,
                _ => self.parsed(input),
            };
            if (*h).size & GREW != 0 {
                // Do not learn from garbage, and only a bit at a time.
                let live = Header::held_units(h).saturating_sub((*h).dead) as usize * 8;
                let live = live.saturating_sub(HEADER + size + input + SLACK + left);
                learn(hint, room, live.min(room * 2 + MIN_CHUNK), true);
            } else if left <= room {
                learn(hint, room, room - left, false);
            }
        }
    }
}

/// True for one in `n` calls on average, a power of two. Calls that take turns
/// do not get the same answers each time.
#[inline(always)]
fn is_drawn(n: u32) -> bool {
    let next = DRAWS.get().wrapping_mul(0x915f_77f5).wrapping_add(1);
    DRAWS.set(next);
    next >> 16 & (n - 1) == 0
}
/// True once in 16 calls.
#[inline(always)]
fn is_turn() -> bool {
    let ticks = TICKS.get().wrapping_add(1);
    TICKS.set(ticks);
    ticks % 16 == 0
}
#[cold]
#[inline(never)]
fn learn(hint: &AtomicU16, room: usize, used: usize, grown: bool) {
    let now = hint.load(Ordering::Relaxed) as usize;
    let want = used.min(MAX_ROOM - UNIT).div_ceil(UNIT).max(1);
    let next = if now == 0 {
        want
    } else if grown {
        want.max(now)
    } else {
        if used * 2 > room {
            return;
        }
        want.max(now - now / 4)
    };
    if next != now {
        hint.store(next as u16, Ordering::Relaxed);
    }
}

/// A header that is known to exist.
pub type Block = NonNull<Header>;
