//! Moving the content of a whole message to another one.
//!
//! The root of a message cannot leave its block, because owners point to the
//! block. So the target gets a byte copy of the root, and a share of the block
//! with everything that the root points to. The source is empty after that. Its
//! owner sees that the block is shared, and starts a new one at the next change.
//!
//! # Safety
//!
//! As in [`node`](super::node), for two separate messages of the type `t`. The
//! caller has the only access to both.
use super::block::Header;
use super::node::{Node, clear_node};
use super::table::Table;
use std::ptr;

/// A smaller message is copied. That takes less time and memory.
const SHARE_FROM: usize = 1024;

/// A share in the block of another message.
struct Share(*mut Header);
// SAFETY: shared blocks can go to other threads, and be freed there.
unsafe impl Send for Share {}
// SAFETY: a shared reference gives no access to the block.
unsafe impl Sync for Share {}
impl Drop for Share {
    fn drop(&mut self) {
        // SAFETY: this is one owner of a live block.
        unsafe {
            if Header::leave(self.0) {
                Header::free(self.0);
            }
        }
    }
}

/// Moves the content of `from` to `m`, which has no fields and is owned by `h`.
/// `donor` owns `from`. False when copying is better, or the only way: nothing
/// has changed then.
pub unsafe fn take(
    h: *mut Header,
    m: *mut Node,
    donor: *mut Header,
    from: *mut Node,
    t: &'static Table,
) -> bool {
    // SAFETY: by the contract. After the move only `m` refers to what `from` did.
    unsafe {
        // A child shares its block with others. A chain of kept blocks could get
        // too long, so the donor keeps none. And the target keeps only one: how
        // much of it is in use later is not known, so more could pile up.
        let whole =
            ptr::eq(Header::root(donor), from) && Header::unique(donor) && !ptr::eq(h, donor);
        if !whole || Header::may_keep_message(donor) || Header::may_keep_message(h) {
            return false;
        }
        let content = Header::used(donor, t.size as usize) + Header::input_len(donor);
        if content < SHARE_FROM && !Header::is_pinned(donor) {
            return false;
        }
        ptr::copy_nonoverlapping(from.cast::<u8>(), m.cast(), t.size as usize);
        clear_node(from, t.words);
        let held = Header::held(donor);
        Header::waste(donor, held);
        Header::share(donor);
        Header::keep_message(h, Share(donor), held);
        true
    }
}
