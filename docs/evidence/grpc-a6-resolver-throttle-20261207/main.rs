//! In-module probe for the exact production RetryThrottler and CallRetryThrottle.
#![allow(dead_code, unused_imports)]
mod status {
    pub use pbrs_grpc::{Code, Pushback, Status};
}
pub use status::Pushback;
mod service_config;

use service_config::{CallRetryThrottle, RetryThrottler, ServiceConfig, SharedServiceConfig};
use status::{Code, Status};
use std::collections::BTreeSet;
use std::hint::black_box;
use std::sync::{Arc, Barrier};
use std::time::Instant;

#[derive(Clone, Copy)]
enum Work {
    Public,
    Terminal,
}
#[derive(Clone, Copy)]
enum State {
    Fixed,
    Updated,
    Stale,
}

fn config(max: u32, ratio: u32) -> ServiceConfig {
    ServiceConfig::parse_value(&serde_json::json!({
        "retryThrottling": {"maxTokens": max, "tokenRatio": ratio}
    }))
    .expect("valid throttle config")
}

fn selected_bucket(state: State) -> (Arc<RetryThrottler>, Arc<RetryThrottler>) {
    // Each cell starts full with refill of exactly one. No completion saturates
    // unexpectedly: each worker debits before credit, with capacity much larger
    // than the number of workers. The logical number of updates is identical.
    let first_max = if matches!(state, State::Fixed) {
        512
    } else {
        256
    };
    let settings = SharedServiceConfig::new(config(first_max, 1));
    let before = settings.get().unwrap().throttler.as_ref().unwrap().clone();
    if !matches!(state, State::Fixed) {
        settings.set(config(512, 1));
    }
    let latest = settings.get().unwrap().throttler.as_ref().unwrap().clone();
    let which = if matches!(state, State::Stale) {
        before
    } else {
        latest.clone()
    };
    (which, latest)
}

fn pin(cpu: usize) {
    assert!(cpu < libc::CPU_SETSIZE as usize);
    // Linux affinity of the calling OS thread; every runtime is current-thread.
    let mut mask: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    unsafe {
        libc::CPU_ZERO(&mut mask);
        libc::CPU_SET(cpu, &mut mask);
        assert_eq!(
            libc::sched_setaffinity(0, std::mem::size_of_val(&mask), &mask),
            0,
            "affinity for CPU {cpu}: {}",
            std::io::Error::last_os_error()
        );
    }
}

fn cpu_ns() -> u64 {
    let mut result = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut result) },
        0
    );
    (result.tv_sec as u64) * 1_000_000_000 + result.tv_nsec as u64
}

async fn cycles<const TERMINAL: bool>(
    bucket: &RetryThrottler,
    settlement: &CallRetryThrottle,
    peer: &Status,
    iterations: usize,
    phase: usize,
    sample_every: usize,
    samples: &mut Vec<u64>,
) -> usize {
    let mut allowed = 0;
    for i in 0..iterations {
        let sampled = sample_every != 0 && ((i + phase) & (sample_every - 1)) == 0;
        let start = sampled.then(Instant::now);
        let permit = if TERMINAL {
            let permit = settlement.failure_allows_retry(black_box(peer));
            settlement.success();
            permit
        } else {
            black_box(bucket.on_failure().await);
            black_box(bucket.on_success().await);
            bucket.retry_allowed().await
        };
        allowed += usize::from(black_box(permit));
        if let Some(start) = start {
            samples.push(start.elapsed().as_nanos().try_into().unwrap());
        }
    }
    allowed
}

fn run(
    verify: bool,
    mode: Work,
    state: State,
    cpus: &[usize],
    iterations: usize,
    warm: usize,
    sample_every: usize,
) {
    assert!(sample_every == 0 || sample_every.is_power_of_two());
    let (bucket, current) = selected_bucket(state);
    let runtime = || {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
    };
    let main_runtime = runtime();
    let before = main_runtime.block_on(bucket.tokens());
    let current_before = main_runtime.block_on(current.tokens());
    assert_eq!(current_before, 512.0);
    assert!(before == 256.0 || before == 512.0);
    let barrier = Barrier::new(cpus.len() + 1);
    let (mut samples, wall, cpu) = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(cpus.len());
        for (worker, cpu) in cpus.iter().copied().enumerate() {
            let barrier = &barrier;
            let bucket = &bucket;
            handles.push(scope.spawn(move || {
                pin(cpu);
                let rt = runtime();
                let codes = BTreeSet::from([Code::Unavailable]);
                let settlement = CallRetryThrottle::new(bucket, Some(&codes));
                let peer = Status::unavailable("peer returned UNAVAILABLE");
                let mut samples = Vec::with_capacity(if sample_every == 0 {
                    0
                } else {
                    iterations.div_ceil(sample_every) + 1
                });
                let phase = worker * 17;
                rt.block_on(async {
                    let before = match mode {
                        Work::Public => {
                            cycles::<false>(
                                bucket,
                                &settlement,
                                &peer,
                                warm,
                                phase,
                                0,
                                &mut samples,
                            )
                            .await
                        }
                        Work::Terminal => {
                            cycles::<true>(bucket, &settlement, &peer, warm, phase, 0, &mut samples)
                                .await
                        }
                    };
                    assert_eq!(before, warm);
                    barrier.wait(); // all setup and warm work complete
                    barrier.wait(); // parent opened the timed interval
                    let permitted = match mode {
                        Work::Public => {
                            cycles::<false>(
                                bucket,
                                &settlement,
                                &peer,
                                iterations,
                                phase,
                                sample_every,
                                &mut samples,
                            )
                            .await
                        }
                        Work::Terminal => {
                            cycles::<true>(
                                bucket,
                                &settlement,
                                &peer,
                                iterations,
                                phase,
                                sample_every,
                                &mut samples,
                            )
                            .await
                        }
                    };
                    barrier.wait(); // all measured work complete
                    barrier.wait(); // parent closed the timed interval
                    assert_eq!(permitted, iterations);
                });
                samples
            }));
        }
        barrier.wait();
        let start_wall = Instant::now();
        let start_cpu = cpu_ns();
        barrier.wait();
        barrier.wait();
        let cpu = cpu_ns() - start_cpu;
        let wall = start_wall.elapsed().as_nanos();
        barrier.wait();
        let mut samples = Vec::new();
        for handle in handles {
            samples.append(&mut handle.join().unwrap());
        }
        (samples, wall, cpu)
    });
    assert_eq!(main_runtime.block_on(bucket.tokens()), before);
    assert_eq!(main_runtime.block_on(current.tokens()), current_before);
    if verify {
        println!(
            "ok cycles={} worker_count={} selected_full={} current_full={}",
            iterations * cpus.len(),
            cpus.len(),
            before,
            current_before
        );
        return;
    }
    samples.sort_unstable();
    let percentile = |p: usize| {
        if samples.is_empty() {
            0
        } else {
            samples[(p * samples.len()).div_ceil(100) - 1] // nearest rank
        }
    };
    println!(
        "{},{},{},{},{},{},{},{}",
        iterations * cpus.len(),
        wall,
        cpu,
        samples.len(),
        percentile(50),
        percentile(95),
        percentile(99),
        before
    );
}

fn main() {
    let argv: Vec<_> = std::env::args().collect();
    assert_eq!(
        argv.len(),
        8,
        "verify|measure public|terminal fixed|updated|stale cpu-list iterations warmup sample-period"
    );
    let verify = match argv[1].as_str() {
        "verify" => true,
        "measure" => false,
        _ => panic!("action"),
    };
    let work = match argv[2].as_str() {
        "public" => Work::Public,
        "terminal" => Work::Terminal,
        _ => panic!("work"),
    };
    let state = match argv[3].as_str() {
        "fixed" => State::Fixed,
        "updated" => State::Updated,
        "stale" => State::Stale,
        _ => panic!("state"),
    };
    let cpus: Vec<_> = argv[4].split(',').map(|x| x.parse().unwrap()).collect();
    let unique: BTreeSet<_> = cpus.iter().collect();
    assert!(!cpus.is_empty() && unique.len() == cpus.len());
    let parse = |i: usize| argv[i].parse::<usize>().unwrap();
    run(verify, work, state, &cpus, parse(5), parse(6), parse(7));
}
