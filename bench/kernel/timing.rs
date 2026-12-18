#[cfg(not(feature = "count"))]
fn cpu_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes exactly one timespec to this live buffer.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) },
        0
    );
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
        let start = cpu_ns();
        for sample in &mut samples {
            let wall = std::time::Instant::now();
            batch();
            *sample = wall.elapsed().as_nanos();
        }
        let cpu = cpu_ns() - start;
        samples.sort_unstable();
        println!("{cpu} {} {}", samples[127], samples[253]);
    }
}
