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
/// Every deferred message takes three points and every use of slots adds
/// four, so more than three quarters of the messages have to need slots.
/// Building them in vain costs up to twice what the single pass saves, so
/// the guess breaks even at half to two thirds.
const COST: u8 = 3;
const GAIN: u8 = COST + 1;
/// High enough that a random order rarely gets here with a smaller share.
const ENOUGH: u8 = 16;
const MOST: u8 = 22;
/// How often a message is deferred anyway, to notice a change. The next ones
/// are deferred too until one of them needs its slots.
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
        if entry.score >= ENOUGH && entry.turn != 0 {
            entry.turn = (entry.turn + 1) % PROBE;
            if entry.turn != 0 {
                return true;
            }
        }
        entry.score = entry.score.saturating_sub(COST);
        false
    })
    .unwrap_or(false)
}

/// Count a message that is deferred without asking.
#[inline(always)]
pub(super) fn deferred(table: MiniTablePtr) {
    update(table, |entry| {
        entry.score = entry.score.saturating_sub(COST)
    });
}

/// A deferred message of this type needed its slots after all.
#[inline]
pub(super) fn needed_slots(table: MiniTablePtr) {
    update(table, |entry| {
        entry.score = (entry.score + GAIN).min(MOST);
        entry.turn = entry.turn.max(1);
    });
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

    fn table(n: usize) -> MiniTablePtr {
        MiniTablePtr(std::ptr::without_provenance(n << 4))
    }

    /// How many of these messages get their slots right away.
    fn run(table: MiniTablePtr, full: impl Iterator<Item = bool>) -> usize {
        full.filter(|&full| {
            let built = wants_slots(table);
            if full && !built {
                needed_slots(table);
            }
            built
        })
        .count()
    }

    #[test]
    fn only_types_that_mostly_need_slots_get_them() {
        // Full use starts soon, and a probe every sixteen messages remains.
        assert!((920..=930).contains(&run(table(1), (0..1000).map(|_| true))));
        // Forwarding ends it soon.
        assert!(run(table(1), (0..1000).map(|_| false)) < 16);
        assert_eq!(run(table(1), (0..1000).map(|_| false)), 0);

        for percent in [10, 25, 50, 60] {
            let even = (0..100_000).map(|i| (i + 1) * percent / 100 > i * percent / 100);
            assert_eq!(run(table(2), even), 0, "{percent}");
            let mut state = 0x9e37_79b9_7f4a_7c15_u64;
            let random = (0..100_000).map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 32) % 100 < percent as u64
            });
            let built = run(table(3), random);
            assert!(
                built < if percent > 50 { 20_000 } else { 3_000 },
                "{percent} {built}"
            );
        }
        let even = (0..100_000).map(|i| i % 10 != 0);
        assert!(run(table(4), even) > 50_000);
    }

    #[test]
    fn a_new_type_or_an_unusual_message_starts_over() {
        run(table(1), (0..100).map(|_| true));
        assert!((0..2).any(|_| wants_slots(table(1))));
        keep_deferring(table(1));
        assert!(!(0..2).any(|_| wants_slots(table(1))));

        run(table(1), (0..100).map(|_| true));
        // This one has the same place.
        let other = table(1 + (1 << 12));
        assert!(!wants_slots(other));
        assert!(!(0..2).any(|_| wants_slots(table(1))));
    }
}
