//! Entry points for `fuzz/kernel`. They run the programs of the other tests,
//! but the fuzzer's input makes the choices that a random number makes there.
use super::*;
use crate::kernel::spec::TableSet;
use std::cell::RefCell;

thread_local! {
    /// The rest of the input, last byte first.
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}
fn fill(data: &[u8]) {
    INPUT.set(data.iter().rev().copied().collect());
}
/// A number of `bytes` bytes, or `None` at the end of the input. The generator
/// goes on by itself then.
pub(super) fn next(bytes: usize) -> Option<u64> {
    INPUT.with_borrow_mut(|input| {
        let first = u64::from(input.pop()?);
        let more = (1..bytes).map(|_| u64::from(input.pop().unwrap_or(0)));
        Some(more.fold(first, |all, byte| all << 8 | byte))
    })
}
/// Takes all that is left.
pub(super) fn rest() -> Vec<u8> {
    INPUT.take().into_iter().rev().collect()
}
/// Runs `f` with choices that do not depend on the input.
pub(super) fn without<T>(f: impl FnOnce() -> T) -> T {
    let input = INPUT.take();
    let value = f();
    INPUT.set(input);
    value
}

fn start(data: &[u8]) -> Rng {
    fill(data);
    let mut rng = Rng(0);
    scatter::set(rng.one_in(2));
    rng
}
/// Parses with every engine from whole, joined, pinned and cut input, writes in
/// every way and merges. Compares with reflection.
pub fn parse(data: &[u8]) {
    let mut rng = start(data);
    if rng.one_in(8) {
        TYPES.with(|types| extensions::message_set(types, &mut rng));
    } else {
        differential::any(&mut rng);
    }
}
thread_local! {
    static TYPES: extensions::Types = extensions::Types::new();
    static EDITS: TableSet = edits::tables();
    static LISTS: TableSet = lists::tables();
}
/// Changes some messages, and Rust values that should stay equal to them.
pub fn edit(data: &[u8]) {
    let mut rng = start(data);
    let steps = 60;
    // SAFETY: the messages of a program go before the tables of its thread.
    unsafe {
        match rng.below(8) {
            0..=2 => EDITS.with(|set| edits::program(set.get(0), &mut rng, steps)),
            3 | 4 => {
                let field = rng.below(5);
                LISTS.with(|set| lists::any(set.get(0), field, &mut rng, steps));
            }
            5 | 6 => {
                let which = rng.below(7);
                maps::any(which, &mut rng);
            }
            _ => TYPES.with(|types| extensions::program(types, &mut rng, steps)),
        }
    }
}
