//! The owner of a message.
//!
//! [`Owned`] is one pointer when its type has a static table. A message with a
//! runtime table carries the table beside it.
use super::block::{Block, Header};
use super::encode;
use super::node::{Node, clear_node};
use super::parse::{self, Options, Source};
use super::table::Table;
use super::{Failure, copy};
use std::ptr::NonNull;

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
pub struct Owned<D: Describe> {
    block: Block,
    desc: D,
}
// SAFETY: shared messages are only read, and the count is atomic. Kept input is
// `Send + Sync`. The last owner frees everything, on any thread.
unsafe impl<D: Describe + Send> Send for Owned<D> {}
// SAFETY: as above.
unsafe impl<D: Describe + Sync> Sync for Owned<D> {}

impl<D: Describe> Owned<D> {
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
            Owned { block, desc }
        }
    }
    /// Reads a message. The input is copied once, next to the message.
    #[inline(always)]
    pub fn parse(desc: D, wire: &[u8], options: Options) -> Result<Self, Failure> {
        let block = parse::parse(desc.table(), wire, options)?;
        Ok(Owned { block, desc })
    }
    /// Reads input that comes in several parts, and copies it.
    pub fn parse_parts(desc: D, parts: &[&[u8]], options: Options) -> Result<Self, Failure> {
        let block = parse::parse_parts(desc.table(), parts, options)?;
        Ok(Owned { block, desc })
    }
    /// Reads input that the message then keeps. See [`parse::parse_pinned`].
    pub fn parse_pinned<S: Source>(desc: D, source: S, options: Options) -> Result<Self, Failure> {
        let block = parse::parse_pinned(desc.table(), source, options)?;
        Ok(Owned { block, desc })
    }

    #[inline(always)]
    pub fn table(&self) -> &'static Table {
        self.desc.table()
    }
    /// The block of the message, which is shared or not.
    #[inline(always)]
    pub fn block(&self) -> &Block {
        &self.block
    }
    #[inline(always)]
    pub fn root(&self) -> *const Node {
        // SAFETY: the block is live.
        unsafe { Header::root(self.block.as_ptr()) }
    }
    /// The entry to every change. Copies a shared message, and compacts one
    /// that is mostly garbage: no pointer into it can exist here.
    ///
    /// A pointer that is kept for many changes prevents compaction meanwhile.
    #[inline(always)]
    pub fn edit(&mut self) -> (*mut Header, *mut Node) {
        // SAFETY: the block is live.
        unsafe {
            let h = self.block.as_ptr();
            if !Header::unique(h) || Header::wasteful(h) {
                self.replace();
            }
            (self.block.as_ptr(), Header::root(self.block.as_ptr()))
        }
    }
    /// The same for a caller that has pointers into this message from `edit`.
    /// It still copies a shared message, but does not compact one.
    #[inline(always)]
    pub fn edit_in_place(&mut self) -> (*mut Header, *mut Node) {
        // SAFETY: the block is live.
        unsafe {
            if !Header::unique(self.block.as_ptr()) {
                self.replace();
            }
            (self.block.as_ptr(), Header::root(self.block.as_ptr()))
        }
    }
    #[cold]
    #[inline(never)]
    fn replace(&mut self) {
        // SAFETY: the block is live and has this type.
        unsafe {
            let h = self.block.as_ptr();
            let new = if Header::wasteful(h) {
                copy::compact(h, self.table())
            } else {
                copy::unshare(h, self.table())
            };
            let new = Owned {
                block: NonNull::new_unchecked(new),
                desc: self.desc.clone(),
            };
            *self = new;
        }
    }
    /// Frees garbage and spare space now.
    pub fn compact(&mut self) {
        // SAFETY: the block is live and has this type.
        unsafe {
            let new = copy::compact(self.block.as_ptr(), self.table());
            *self = Owned {
                block: NonNull::new_unchecked(new),
                desc: self.desc.clone(),
            };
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
        let new = unsafe { copy::unshare(self.block.as_ptr(), self.table()) };
        // SAFETY: a copy is never null.
        Owned {
            block: unsafe { NonNull::new_unchecked(new) },
            desc: self.desc.clone(),
        }
    }
    /// Bytes of memory that this message holds, without pinned input.
    pub fn held(&self) -> usize {
        // SAFETY: the block is live.
        unsafe { Header::held(self.block.as_ptr()) }
    }
    /// The encoded message, in a vector of exactly that size.
    #[inline(always)]
    pub fn encode(&self) -> Result<Vec<u8>, Failure> {
        // SAFETY: the root has this type.
        unsafe { encode::to_vec(self.root(), self.table()) }
    }
}
impl<D: Describe> Clone for Owned<D> {
    #[inline(always)]
    fn clone(&self) -> Self {
        // SAFETY: the block is live.
        unsafe { Header::share(self.block.as_ptr()) };
        Owned {
            block: self.block,
            desc: self.desc.clone(),
        }
    }
}
impl<D: Describe> Drop for Owned<D> {
    #[inline]
    fn drop(&mut self) {
        // SAFETY: only the last owner frees the block.
        unsafe {
            let h = self.block.as_ptr();
            if Header::leave(h) {
                let t = self.desc.table();
                t.hints.learn_build(h, t.size as usize);
                Header::free(h);
            }
        }
    }
}
