// This module contains only the counter fields and functions under test.
#[allow(dead_code)]
mod measured {
    use std::task::{Context, Waker};

    include!("queue.rs");

    use std::hint::black_box;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::Wake;
    use std::time::Instant;

    #[derive(Default)]
    struct Task(AtomicUsize);

    impl Wake for Task {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn run(op: &str, n: usize, rounds: usize) {
        let mut counts = Counts::default();
        let mut slots = vec![None; n];
        let tasks: Vec<_> = (0..n * 2).map(|_| Arc::new(Task::default())).collect();
        let handles: Vec<_> = tasks.iter().cloned().map(Waker::from).collect();
        let poll = |counts: &mut Counts, slot: &mut _, i: usize| {
            let cx = Context::from_waker(&handles[i]);
            counts.wait_send_capacity(&cx, slot);
            if !counts.wakes.is_empty() {
                std::mem::take(&mut counts.wakes).run();
            }
        };
        let drain = |counts: &mut Counts| {
            counts.mark_send_capacity_change();
            std::mem::take(&mut counts.wakes).run();
        };
        if op != "burst" {
            for (i, slot) in slots.iter_mut().enumerate() {
                poll(&mut counts, slot, i);
            }
        }
        let start = Instant::now();
        for round in 0..rounds {
            let offset = if op == "replace" && round % 2 == 0 {
                n
            } else {
                0
            };
            for (i, slot) in slots.iter_mut().enumerate() {
                if op == "cancel" {
                    *slot = None;
                }
                poll(&mut counts, slot, i + offset);
            }
            if op == "burst" {
                drain(&mut counts);
                slots.fill(None);
            }
            black_box(&counts);
        }
        let nanos = start.elapsed().as_nanos();
        if op != "burst" {
            assert_eq!(counts.send_capacity_waiters.len(), n);
            drain(&mut counts);
        }
        for (i, task) in tasks.iter().enumerate() {
            let second = op == "replace" && rounds % 2 == 1;
            let expected = if (i >= n) != second {
                0
            } else if op == "burst" {
                rounds
            } else {
                1
            };
            assert_eq!(task.0.load(Ordering::Relaxed), expected);
        }
        println!("{nanos}");
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    measured::run(&args[1], args[2].parse().unwrap(), args[3].parse().unwrap());
}
