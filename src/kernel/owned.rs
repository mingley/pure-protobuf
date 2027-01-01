//! The owner of a message.
//!
//! [`Owned`] points to the block of its message. It also has space for the input
//! of a tiny one, up to [`TINY`] bytes:
//!
//! | `state` | The message |
//! |---|---|
//! | pointer to a block | built |
//! | `len << 1 \| 1` | not built: `tiny` holds `len` bytes of checked input |
//!
//! A program that only keeps, copies or forwards a tiny message needs no memory
//! for it. The first look at the message builds it. That parses the input again,
//! so types whose tiny messages are read most of the time are built at once.
//! [`Hints::is_read`](super::block::Hints) knows that from earlier messages.
//!
//! Example: `08 05` is checked and stored with `state` 5. `clone` copies three
//! words and `encode` two bytes. The first getter parses `08 05` into a block,
//! and puts its address into `state`. If two threads do that at once, one wins
//! and the other frees its block. `tiny` stays as it is, because a borrow of
//! those bytes may still be in use.
//!
//! A message with a runtime table carries the table beside all that.
use super::block::{Block, Header};
use super::encode;
use super::node::{Node, clear_node};
use super::parse::{self, Options, Source, TINY};
use super::table::Table;
use super::{Failure, copy};
use std::mem::MaybeUninit;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicPtr, Ordering};

/// Says which table a message has.
///
/// # Safety
/// `table` always returns the same table for one value and its clones. The
/// table is valid, and its data layout is the one that the accessors use.
pub unsafe trait Describe: Clone {
    fn table(&self) -> &'static Table;
}
// SAFETY: a reference to one table.
unsafe impl Describe for &'static Table {
    #[inline(always)]
    fn table(&self) -> &'static Table {
        self
    }
}

/// A message: shared when cloned, copied before the first change.
#[repr(C)]
pub struct Owned<D: Describe> {
    // A move reads 16 bytes and then eight. In this order each of them was
    // written by one store. Otherwise the first read has to wait.
    tiny: MaybeUninit<[u8; TINY]>,
    /// See the module. Changes through a shared reference only once, from tiny
    /// input to the block that is made of it.
    state: AtomicPtr<Header>,
    desc: D,
}
// SAFETY: shared messages are only read, and the count is atomic. Kept input is
// `Send + Sync`. The last owner frees everything, on any thread.
unsafe impl<D: Describe + Send> Send for Owned<D> {}
// SAFETY: as above. `state` is atomic, and `tiny` never changes while shared.
unsafe impl<D: Describe + Sync> Sync for Owned<D> {}

/// The number of input bytes, if `state` is not a block.
#[inline(always)]
fn tiny_len(state: *mut Header) -> Option<usize> {
    (state.addr() & 1 != 0).then_some(state.addr() >> 1)
}

/// Up to 16 bytes, and zeroes after them. Made in registers, because a move of
/// the owner would wait for bytes that were stored in several pieces.
#[inline(always)]
pub(super) fn pad(wire: &[u8]) -> [u8; TINY] {
    let n = wire.len();
    let (low, high) = if let (Some(a), Some(b)) = (wire.first_chunk(), wire.last_chunk()) {
        let (a, b) = (u64::from_le_bytes(*a), u64::from_le_bytes(*b));
        // The two overlap in 16 - n bytes.
        (a, if n == 8 { 0 } else { b >> (8 * (TINY - n)) })
    } else if let (Some(a), Some(b)) = (wire.first_chunk(), wire.last_chunk()) {
        let (a, b) = (u32::from_le_bytes(*a), u32::from_le_bytes(*b));
        (u64::from(a) | u64::from(b) << (8 * (n - 4)), 0)
    } else if n > 0 {
        let byte = |i: usize| u64::from(wire[i]) << (8 * i);
        (byte(0) | byte(n / 2) | byte(n - 1), 0)
    } else {
        (0, 0)
    };
    #[cfg(target_arch = "x86_64")]
    // SAFETY: SSE2 is always there, and both types are 16 plain bytes.
    unsafe {
        use std::arch::x86_64::{__m128i, _mm_set_epi64x};
        std::mem::transmute::<__m128i, [u8; TINY]>(_mm_set_epi64x(high as i64, low as i64))
    }
    #[cfg(not(target_arch = "x86_64"))]
    (u128::from(high) << 64 | u128::from(low)).to_le_bytes()
}

impl<D: Describe> Owned<D> {
    /// The owner of a block, which has one for this.
    #[inline(always)]
    fn of(block: Block, desc: D) -> Self {
        Owned {
            state: AtomicPtr::new(block.as_ptr()),
            // Moves copy this, and would wait for what was here before.
            tiny: MaybeUninit::zeroed(),
            desc,
        }
    }
    #[inline(always)]
    pub fn new(desc: D) -> Self {
        let t = desc.table();
        // SAFETY: a fresh block. The root is made empty at once.
        unsafe {
            let h = Header::block(t.size as usize, 0, t.hints.build_room());
            let Some(block) = NonNull::new(h) else {
                super::block::out_of_memory(t.size as usize)
            };
            clear_node(Header::root(h), t.words);
            Owned::of(block, desc)
        }
    }
    /// Reads a message. The input is copied once, next to the message.
    #[inline(always)]
    pub fn parse(desc: D, wire: &[u8], options: Options) -> Result<Self, Failure> {
        Self::parse_if(desc, wire, options, |_| true)
    }
    /// The same, if `also` agrees. It gets the built message, but that may be
    /// gone afterwards.
    #[inline(always)]
    pub fn parse_if(
        desc: D,
        wire: &[u8],
        options: Options,
        also: impl Fn(*const Node) -> bool,
    ) -> Result<Self, Failure> {
        // What builds the message later knows neither a budget nor extensions.
        let hints = &desc.table().hints;
        if wire.len() <= TINY
            && options.budget.is_none()
            && options.registry.is_none()
            && !hints.build_at_once()
        {
            if parse::check(desc.table(), wire, options.partial, &also)? {
                return Ok(Owned {
                    state: AtomicPtr::new(Self::tiny_state(wire.len())),
                    tiny: MaybeUninit::new(pad(wire)),
                    desc,
                });
            }
            // It has to be built anyway, so the check was in vain.
            hints.learn_read(true);
        }
        let new = Self::parse_now(desc, wire, options)?;
        if also(new.root()) {
            Ok(new)
        } else {
            Err(Failure::Malformed)
        }
    }
    #[inline(always)]
    fn parse_now(desc: D, wire: &[u8], options: Options) -> Result<Self, Failure> {
        let block = parse::parse(desc.table(), wire, options)?;
        Ok(Owned::of(block, desc))
    }
    /// Reads input that comes in several parts, and copies it.
    pub fn parse_parts(desc: D, parts: &[&[u8]], options: Options) -> Result<Self, Failure> {
        let block = parse::parse_parts(desc.table(), parts, options)?;
        Ok(Owned::of(block, desc))
    }
    /// Reads input that the message then keeps. See [`parse::parse_pinned`].
    pub fn parse_pinned<S: Source>(desc: D, source: S, options: Options) -> Result<Self, Failure> {
        let block = parse::parse_pinned(desc.table(), source, options)?;
        Ok(Owned::of(block, desc))
    }

    #[inline(always)]
    pub fn table(&self) -> &'static Table {
        self.desc.table()
    }
    /// The block of the message, which is shared or not.
    #[inline(always)]
    fn block(&self) -> *mut Header {
        // Pairs with the release in `build`: the block is there for this thread.
        let state = self.state.load(Ordering::Acquire);
        if tiny_len(state).is_some() {
            return self.look();
        }
        state
    }
    /// The same for the only user of this owner.
    #[inline(always)]
    pub fn block_mut(&mut self) -> &mut Block {
        if tiny_len(*self.state.get_mut()).is_some() {
            self.look();
        }
        // SAFETY: a pointer to a block is not null, and has the same layout.
        unsafe { &mut *ptr::from_mut(self.state.get_mut()).cast::<Block>() }
    }
    /// Builds a tiny message for someone who reads or changes it.
    #[cold]
    #[inline(never)]
    fn look(&self) -> *mut Header {
        self.table().hints.learn_read(true);
        self.build()
    }
    /// Builds a tiny message.
    fn build(&self) -> *mut Header {
        let Some(wire) = self.tiny() else {
            // Another thread was faster.
            return self.state.load(Ordering::Acquire);
        };
        let t = self.table();
        // Whether fields may be missing was decided before.
        let options = Options {
            partial: true,
            ..Options::default()
        };
        let Ok(block) = parse::parse(t, wire, options) else {
            // The input is known to be valid.
            super::block::out_of_memory(t.size as usize)
        };
        let (old, new) = (Self::tiny_state(wire.len()), block.as_ptr());
        let (success, failure) = (Ordering::AcqRel, Ordering::Acquire);
        match self.state.compare_exchange(old, new, success, failure) {
            Ok(_) => new,
            Err(first) => {
                // SAFETY: nobody else knows this block.
                unsafe { Header::free(new) };
                first
            }
        }
    }
    #[inline(always)]
    fn tiny_state(len: usize) -> *mut Header {
        ptr::without_provenance_mut(len << 1 | 1)
    }
    /// The input, if the message was not built.
    #[inline(always)]
    fn tiny(&self) -> Option<&[u8]> {
        let len = tiny_len(self.state.load(Ordering::Acquire))?;
        // SAFETY: such a state comes with that many bytes. They do not change
        // while this owner is borrowed, also when the message is built.
        Some(unsafe { std::slice::from_raw_parts(self.tiny.as_ptr().cast(), len) })
    }
    /// The input of a message that did not change since.
    #[inline(always)]
    pub fn input(&self) -> Option<&[u8]> {
        if let Some(wire) = self.tiny() {
            return Some(wire);
        }
        // SAFETY: the root is live, and its input too.
        unsafe {
            let Node { src, src_len, .. } = *self.root();
            (!src.is_null()).then(|| std::slice::from_raw_parts(src, src_len as usize))
        }
    }
    #[inline(always)]
    pub fn root(&self) -> *const Node {
        // SAFETY: the block is live.
        unsafe { Header::root(self.block()) }
    }
    /// The entry to every change. Copies a shared message, and compacts one
    /// that is mostly garbage: no pointer into it can exist here.
    ///
    /// A pointer that is kept for many changes prevents compaction meanwhile.
    #[inline(always)]
    pub fn edit(&mut self) -> (*mut Header, *mut Node) {
        // SAFETY: the block is live.
        unsafe {
            let mut h = self.block_mut().as_ptr();
            if !Header::unique(h) || Header::wasteful(h) {
                h = self.replace();
            }
            (h, Header::root(h))
        }
    }
    /// The same for a caller that has pointers into this message from `edit`.
    /// It still copies a shared message, but does not compact one.
    #[inline(always)]
    pub fn edit_in_place(&mut self) -> (*mut Header, *mut Node) {
        // SAFETY: the block is live.
        unsafe {
            let mut h = self.block_mut().as_ptr();
            if !Header::unique(h) {
                h = self.replace();
            }
            (h, Header::root(h))
        }
    }
    #[cold]
    #[inline(never)]
    fn replace(&mut self) -> *mut Header {
        // SAFETY: the block is live and has this type.
        unsafe {
            let h = self.block();
            let new = if Header::wasteful(h) {
                copy::compact(h, self.table())
            } else {
                copy::unshare(h, self.table())
            };
            *self = Owned::of(NonNull::new_unchecked(new), self.desc.clone());
            new
        }
    }
    /// Frees garbage and spare space now.
    pub fn compact(&mut self) {
        // SAFETY: the block is live and has this type.
        unsafe {
            let new = copy::compact(self.block(), self.table());
            *self = Owned::of(NonNull::new_unchecked(new), self.desc.clone());
        }
    }
    /// Joins this message to the one that owns `h`, for use as its child.
    ///
    /// # Safety
    /// The caller is the only owner of `h`, which is not this message.
    #[inline(always)]
    pub unsafe fn give(mut self, h: *mut Header) -> *mut Node {
        // SAFETY: after `edit` this is the only owner. The memory now belongs
        // to `h`, so this owner must not free it.
        unsafe {
            let (donor, m) = self.edit();
            let t = self.table();
            t.hints.learn_build(donor, t.size as usize);
            Header::adopt(h, donor);
            std::mem::forget(self);
            m
        }
    }
    /// A copy that shares nothing.
    pub fn deep_clone(&self) -> Self {
        // SAFETY: the block is live and has this type.
        let new = unsafe { copy::unshare(self.block(), self.table()) };
        // SAFETY: a copy is never null.
        Owned::of(unsafe { NonNull::new_unchecked(new) }, self.desc.clone())
    }
    /// Bytes of memory that this message holds, without pinned input.
    pub fn held(&self) -> usize {
        if self.tiny().is_some() {
            return 0;
        }
        // SAFETY: the block is live.
        unsafe { Header::held(self.block()) }
    }
    /// The encoded message, in a vector of exactly that size.
    #[inline(always)]
    pub fn encode(&self) -> Result<Vec<u8>, Failure> {
        if let Some(wire) = self.tiny() {
            return Ok(wire.to_vec());
        }
        // SAFETY: the root has this type.
        unsafe { encode::to_vec(self.root(), self.table()) }
    }
}
impl<D: Describe> Clone for Owned<D> {
    #[inline(always)]
    fn clone(&self) -> Self {
        let mut state = self.state.load(Ordering::Acquire);
        if tiny_len(state).is_some() && self.table().hints.build_to_share() {
            // Later clones can use the same block.
            state = self.build();
        }
        if tiny_len(state).is_none() {
            // SAFETY: the block is live.
            unsafe { Header::share(state) };
        }
        Owned {
            state: AtomicPtr::new(state),
            tiny: self.tiny,
            desc: self.desc.clone(),
        }
    }
}
impl<D: Describe> Drop for Owned<D> {
    #[inline]
    fn drop(&mut self) {
        let h = *self.state.get_mut();
        let t = self.desc.table();
        if tiny_len(h).is_some() {
            t.hints.learn_read(false);
            return;
        }
        // SAFETY: only the last owner frees the block.
        unsafe {
            if Header::leave(h) {
                t.hints.learn_build(h, t.size as usize);
                Header::free(h);
            }
        }
    }
}
