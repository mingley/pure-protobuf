#[cfg(not(feature = "count"))]
fn clock_ns(clock: libc::clockid_t) -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes exactly one timespec to this live buffer.
    assert_eq!(unsafe { libc::clock_gettime(clock, &mut ts) }, 0);
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

pub fn measure(n: usize, work: impl Fn()) {
    let batch = || {
        for _ in 0..n {
            work();
        }
    };
    for _ in 0..16 {
        batch();
    }
    #[cfg(feature = "count")]
    crate::count::report(batch);
    #[cfg(not(feature = "count"))]
    {
        let mut samples = [0; 256];
        let start = clock_ns(libc::CLOCK_PROCESS_CPUTIME_ID);
        for sample in &mut samples {
            let wall = std::time::Instant::now();
            batch();
            *sample = wall.elapsed().as_nanos();
        }
        let cpu = clock_ns(libc::CLOCK_PROCESS_CPUTIME_ID) - start;
        samples.sort_unstable();
        println!("{cpu} {} {}", samples[127], samples[253]);
    }
}

/// Print the mean CPU time per thread for the work of [`measure`]. `work`
/// gets the position in the thread's own sequence.
#[cfg(not(feature = "count"))]
#[allow(dead_code, reason = "Only one of the two drivers uses threads")]
pub fn measure_threads(n: usize, threads: usize, work: impl Fn(usize) + Sync) {
    let started = std::sync::Barrier::new(threads);
    let run = || {
        (0..16 * n).for_each(&work);
        started.wait();
        let start = clock_ns(libc::CLOCK_THREAD_CPUTIME_ID);
        (0..256 * n).for_each(&work);
        clock_ns(libc::CLOCK_THREAD_CPUTIME_ID) - start
    };
    let total: u64 = std::thread::scope(|scope| {
        let all: Vec<_> = (0..threads).map(|_| scope.spawn(run)).collect();
        all.into_iter().map(|one| one.join().unwrap()).sum()
    });
    println!("{} 0 0", total / threads as u64);
}
