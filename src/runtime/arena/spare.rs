//! Empty arenas that a thread keeps for its next messages.
//!
//! Every payload has been dropped before an arena gets here, and nothing
//! can observe it any more. The unused storage is not scrubbed. A message
//! that is added to another one brings its own arena, so a program that
//! builds a tree needs several at a time.

use super::ArenaInner;
use std::cell::Cell;
use std::rc::Rc;

const MOST: usize = 8;
/// The largest chunk that the arena of a whole message keeps.
const LARGE: usize = 16 * 1024;
/// As above, for the arena of a message that was added to another one.
const SMALL: usize = 1024;

struct Stack {
    len: Cell<usize>,
    arenas: [Cell<Option<Rc<ArenaInner>>>; MOST],
}

thread_local! {
    static SPARE: Stack = const {
        Stack { len: Cell::new(0), arenas: [const { Cell::new(None) }; MOST] }
    };
}

#[inline(always)]
pub(super) fn take() -> Option<Rc<ArenaInner>> {
    SPARE
        .try_with(|spare| {
            let last = spare.len.get().checked_sub(1)?;
            spare.len.set(last);
            spare.arenas.get(last)?.take()
        })
        .ok()
        .flatten()
}

/// Empty an arena and keep it, unless someone can still observe it.
#[inline(always)]
pub(super) fn put(owner: Rc<ArenaInner>) {
    keep(owner, LARGE, true);
}

#[inline(always)]
fn keep(mut owner: Rc<ArenaInner>, most: usize, whole: bool) {
    let Some(arena) = Rc::get_mut(&mut owner) else {
        return;
    };
    arena.message.empty();
    arena.child.empty();
    arena.array.empty();
    arena.map.empty();
    arena.bump.reset(most);
    // The message destructors above may have used this list.
    let _ = SPARE.try_with(|spare| {
        let mut len = spare.len.get();
        if len == MOST && whole {
            // This one has the chunk for the next message of this size.
            len -= 1;
        }
        if let Some(place) = spare.arenas.get(len) {
            place.set(Some(owner));
            spare.len.set(len + 1);
        }
    });
}

/// Keep the arenas that were transferred to one that is going away. Returns
/// the empty vector. Their collections already refer to that arena, and
/// their overflow lists moved there.
#[inline(never)]
pub(super) fn recycle(mut roots: Vec<Rc<ArenaInner>>) -> Vec<Rc<ArenaInner>> {
    while let Some(root) = roots.pop() {
        keep(root, SMALL, false);
    }
    roots
}

#[cfg(test)]
pub(super) fn count() -> usize {
    SPARE.with(|spare| spare.len.get())
}

#[cfg(test)]
pub(super) fn clear() {
    while take().is_some() {}
}
