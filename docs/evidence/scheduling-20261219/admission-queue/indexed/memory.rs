// Use the existing counting allocator in a separate executable.
mod allocator;

#[global_allocator]
static GLOBAL: allocator::CountingAlloc = allocator::CountingAlloc;

#[allow(dead_code)]
mod measured {
    use super::allocator::{ALLOCS, ARMED, BYTES};
    use std::hint::black_box;
    use std::sync::Arc;
    use std::sync::atomic::Ordering::Relaxed;
    use std::task::{Context, Waker};

    include!("queue.rs");

    pub fn check(n: usize) {
        let mut counts = Counts::default();
        let mut slots: Vec<_> = std::iter::repeat_with(|| None).take(n).collect();
        let cx = Context::from_waker(black_box(Waker::noop()));
        let mut phase = |name: &str, f: &mut dyn FnMut(&mut Counts, &mut Vec<_>)| {
            ALLOCS.store(0, Relaxed);
            BYTES.store(0, Relaxed);
            ARMED.store(true, Relaxed);
            f(&mut counts, &mut slots);
            black_box((&counts, &slots));
            ARMED.store(false, Relaxed);
            println!(
                "{n},{name},{},{},{}",
                std::mem::size_of_val(&slots[0]),
                ALLOCS.load(Relaxed),
                BYTES.load(Relaxed)
            );
        };
        let mut insert = |counts: &mut Counts, slots: &mut Vec<_>| {
            for slot in slots {
                counts.park(&cx, slot);
                if !counts.wakes.is_empty() {
                    std::mem::take(&mut counts.wakes).run();
                }
            }
        };
        let mut drain = |counts: &mut Counts, slots: &mut Vec<_>| {
            counts.mark_send_capacity_change();
            std::mem::take(&mut counts.wakes).run();
            slots.fill_with(|| None);
        };
        phase("cold", &mut insert);
        phase("repoll", &mut insert);
        phase("cancel", &mut |_, slots| slots.fill_with(|| None));
        phase("refill", &mut insert);
        phase("drain", &mut drain);
        phase("warm", &mut insert);
        phase("second_drain", &mut drain);
    }
}

fn main() {
    for n in [1, 2, 8, 31, 64, 257, 1024] {
        measured::check(n);
    }
}
