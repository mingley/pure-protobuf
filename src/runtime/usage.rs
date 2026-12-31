//! Guess whether a parsed message will need all of its slots.
//!
//! Keeping the verified bytes pays off for a program that forwards messages
//! or changes little. One that changes most fields reads the input twice,
//! once to check it and once to build the slots. Programs tend to treat all
//! messages of a type alike, so each thread remembers what became of the
//! last ones. Types that kept needing slots get them during the check. A
//! wrong guess costs time and never changes a result.

use super::MiniTablePtr;
use std::cell::Cell;

const TYPES: usize = 64;
/// Every deferred message takes one point and every use of slots adds three,
/// so slots have to be needed by more than a third of the messages.
const GAIN: u8 = 3;
const ENOUGH: u8 = 12;
const MOST: u8 = 15;
/// How often a message is deferred anyway, to notice a change.
const PROBE: u8 = 16;

#[derive(Clone, Copy)]
struct Entry {
    table: *const (),
    score: u8,
    turn: u8,
}

thread_local! {
    static SEEN: [Cell<Entry>; TYPES] = const {
        [const {
            Cell::new(Entry { table: std::ptr::null(), score: 0, turn: 0 })
        }; TYPES]
    };
}

#[inline(always)]
fn update<R>(table: MiniTablePtr, change: impl FnOnce(&mut Entry) -> R) -> Option<R> {
    let key = table.0.cast::<()>();
    // Tables are separate allocations. Mix the bits above their alignment.
    let index = (key.addr() >> 4 ^ key.addr() >> 10) % TYPES;
    SEEN.try_with(|seen| {
        let cell = seen.get(index)?;
        let mut entry = cell.get();
        if entry.table != key {
            entry = Entry {
                table: key,
                score: 0,
                turn: 0,
            };
        }
        let result = change(&mut entry);
        cell.set(entry);
        Some(result)
    })
    .ok()
    .flatten()
}

/// Whether to build the slots of the next message of this type right away.
#[inline(always)]
pub(super) fn wants_slots(table: MiniTablePtr) -> bool {
    update(table, |entry| {
        if entry.score >= ENOUGH {
            entry.turn = (entry.turn + 1) % PROBE;
            if entry.turn != 0 {
                return true;
            }
        }
        entry.score = entry.score.saturating_sub(1);
        false
    })
    .unwrap_or(false)
}

/// A deferred message of this type needed its slots after all.
#[inline]
pub(super) fn needed_slots(table: MiniTablePtr) {
    update(table, |entry| entry.score = (entry.score + GAIN).min(MOST));
}

/// The one-pass build gave up on a message of this type. Go back to the
/// check alone, which gives up at a lower cost.
#[cold]
pub(super) fn keep_deferring(table: MiniTablePtr) {
    update(table, |entry| entry.score = 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_follow_what_became_of_earlier_messages() {
        let table = MiniTablePtr(std::ptr::without_provenance(1 << 12));
        assert!(!wants_slots(table));
        for _ in 0..4 {
            assert!(!wants_slots(table));
            needed_slots(table);
        }
        needed_slots(table);
        needed_slots(table);
        // Some messages stay deferred, and enough of them change the guess.
        let mut built = 0;
        for _ in 0..1000 {
            built += usize::from(wants_slots(table));
        }
        assert!((40..200).contains(&built), "{built}");
        assert!(!(0..100).any(|_| wants_slots(table)));

        for _ in 0..5 {
            needed_slots(table);
        }
        let built = (0..160)
            .filter(|_| {
                wants_slots(table) || {
                    needed_slots(table);
                    false
                }
            })
            .count();
        assert_eq!(built, 150);

        // Another type in the same place starts over.
        let other = MiniTablePtr(std::ptr::without_provenance((1 << 12) + (64 << 14)));
        assert!(!wants_slots(other));
        assert!(!wants_slots(table));

        for _ in 0..5 {
            needed_slots(table);
        }
        assert!(wants_slots(table));
        keep_deferring(table);
        assert!(!wants_slots(table));
    }
}
