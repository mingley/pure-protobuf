//! Tests that need more than one module. `fuzz/kernel` runs some of them too.
#![cfg_attr(
    not(test),
    allow(dead_code, unused_imports, reason = "the tests are off")
)]
use super::Failure;
use super::block::scatter;
use super::owned::Owned;
use super::parse::{Options, engine_each};
use super::table::Table;
use bytes::Bytes;

mod differential;
mod edits;
mod extensions;
#[cfg(fuzzing)]
pub mod fuzz;
mod limits;
mod lists;
mod maps;
mod moves;
mod schema;
mod split;
mod statics;
mod tiny;

pub(super) type Message = Owned<&'static Table>;

/// A small generator, so that a failure repeats (SplitMix64).
pub(super) struct Rng(pub u64);
impl Rng {
    pub(super) fn next(&mut self) -> u64 {
        #[cfg(fuzzing)]
        if let Some(v) = fuzz::next(8) {
            return v;
        }
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// A number below `n`.
    pub(super) fn below(&mut self, n: usize) -> usize {
        // The input of a fuzzer should decide much with few bytes.
        #[cfg(fuzzing)]
        if let Some(v) = fuzz::next(if n <= 256 { 1 } else { 4 }) {
            return (v % n.max(1) as u64) as usize;
        }
        (self.next() % n.max(1) as u64) as usize
    }
    pub(super) fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    pub(super) fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
    pub(super) fn pick_from<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len())]
    }
}

/// Runs `f` with values in chunks of their own when `on` is set.
pub(super) fn scattered(on: bool, f: impl FnOnce()) {
    scatter::set(on);
    f();
    scatter::set(false);
}

/// `wire` in parts of random length, each in an allocation of its own, so that
/// Miri sees every read past an end.
pub(super) fn cut(rng: &mut Rng, wire: &[u8], longest: usize) -> Vec<Bytes> {
    let mut parts = Vec::new();
    let mut rest = wire;
    while !rest.is_empty() || rng.one_in(3) {
        let (part, after) = rest.split_at(rng.below(longest + 1).min(rest.len()));
        parts.push(Bytes::from(part.to_vec().into_boxed_slice()));
        rest = after;
    }
    parts
}

/// Parses in every way: each engine, copied, joined and pinned input. All have
/// to agree. Calls `check` with each message.
pub(super) fn parse_all(
    rng: &mut Rng,
    t: &'static Table,
    wire: &[u8],
    mut check: impl FnMut(Message),
) -> Result<(), Failure> {
    parse_all_with(Options::default(), rng, t, wire, |_, m| check(m))
}
pub(super) fn parse_all_with(
    options: Options,
    rng: &mut Rng,
    t: &'static Table,
    wire: &[u8],
    mut check: impl FnMut(&str, Message),
) -> Result<(), Failure> {
    let mut first: Option<Result<(), Failure>> = None;
    engine_each(|| {
        // Tiny messages are built at once, or not.
        t.hints.set_read(rng.pick(&[0, 8]));
        let longest = rng.pick(&[1, 3, 50, 600, 5000]);
        let parts = cut(rng, wire, longest);
        let slices: Vec<&[u8]> = parts.iter().map(|b| &b[..]).collect();
        let whole = Bytes::from(wire.to_vec().into_boxed_slice());
        let all = [
            ("copied", Message::parse(t, wire, options)),
            ("joined", Message::parse_parts(t, &slices, options)),
            ("pinned", Message::parse_pinned(t, whole, options)),
            ("split", Message::parse_pinned(t, parts.clone(), options)),
        ];
        for (how, result) in all {
            let outcome = result.as_ref().map(|_| ()).map_err(|&e| e);
            assert_eq!(
                *first.get_or_insert(outcome),
                outcome,
                "{how} {wire:02x?} {parts:?}"
            );
            if let Ok(message) = result {
                check(how, message);
            }
        }
    });
    first.unwrap_or(Ok(()))
}
