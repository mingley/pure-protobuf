// Single-connection loopback probe. Each row is 14 little-endian u64s:
// RX-10h markers 0..7, polls through submission, on-poll wall ns, thread CPU ns,
// before validation, before spawn, after spawn, first producer poll (raw ns).
use rustix::time::{ClockId, clock_gettime};
use std::cell::Cell;
use std::io::Write;
use std::sync::{
    OnceLock,
    atomic::{
        AtomicU64,
        Ordering::{Acquire, Relaxed, Release},
    },
};

const N: usize = 14;
const FIRST_POLL: usize = 4;
const SUBMITTED: usize = 5;
const POLLS: usize = 7;
const ACTIVE: usize = 8;
const CPU: usize = 9;

#[repr(align(64))]
struct Times([AtomicU64; N]);
static TABLE: OnceLock<Vec<Times>> = OnceLock::new();
thread_local! {
    static CURRENT: Cell<u32> = const { Cell::new(0) };
    // A future may migrate between polls. Both CPU samples for a single
    // poll must belong to this thread and this stream.
    static START: Cell<Option<(u32, u64, u64)>> = const { Cell::new(None) };
}

pub fn start(count: usize) {
    let rows = (0..count)
        .map(|_| Times(std::array::from_fn(|_| AtomicU64::new(0))))
        .collect();
    assert!(TABLE.set(rows).is_ok());
}

fn ns(clock: ClockId) -> u64 {
    let t = clock_gettime(clock);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

fn row(id: u32) -> Option<&'static [AtomicU64; N]> {
    let rows = TABLE.get()?;
    assert_eq!(id & 1, 1);
    Some(&rows[id as usize / 2].0)
}

pub fn current_rpc() -> u32 {
    if TABLE.get().is_none() {
        return 0;
    }
    START.get().expect("handler outside service poll").0
}

pub fn record(id: u32, stage: usize) {
    let Some(fields) = row(id) else { return };
    if stage == SUBMITTED {
        // Stop here even if the same poll also produces DATA and trailers.
        finish(id, true);
        return;
    }
    let time = ns(ClockId::MonotonicRaw);
    assert_eq!(fields[stage].load(Relaxed), 0);
    fields[stage].store(time, Release);
}

#[must_use]
pub struct PollGuard(u32);

pub fn enter(id: u32) -> PollGuard {
    let Some(fields) = row(id) else {
        return PollGuard(0);
    };
    if fields[SUBMITTED].load(Relaxed) != 0 {
        return PollGuard(0);
    }
    let count = fields[POLLS].load(Relaxed);
    let wall = ns(ClockId::MonotonicRaw);
    let cpu = ns(ClockId::ThreadCPUTime);
    assert!(START.replace(Some((id, wall, cpu))).is_none());
    if count == 0 {
        fields[FIRST_POLL].store(wall, Relaxed);
    }
    fields[POLLS].store(count + 1, Relaxed);
    PollGuard(id)
}

fn finish(id: u32, submit: bool) {
    let Some((stream, wall, cpu)) = START.take() else {
        // A guard exiting after submission has nothing more to charge.
        assert!(!submit);
        return;
    };
    assert_eq!(stream, id);
    let cpu_end = ns(ClockId::ThreadCPUTime);
    let wall_end = ns(ClockId::MonotonicRaw);
    let fields = row(id).unwrap();
    assert_eq!(fields[SUBMITTED].load(Relaxed), 0);
    // A future has a single poller at a time. Keep CPU and wall separate:
    // waiting on a lock and OS preemption can occur within an RPC poll.
    for (i, delta) in [
        (ACTIVE, wall_end.checked_sub(wall)),
        (CPU, cpu_end.checked_sub(cpu)),
    ] {
        fields[i].store(fields[i].load(Relaxed) + delta.unwrap(), Relaxed);
    }
    if submit {
        fields[SUBMITTED].store(wall_end, Release);
    }
}

impl Drop for PollGuard {
    fn drop(&mut self) {
        if self.0 != 0 {
            finish(self.0, false);
        }
    }
}

pub fn incoming(id: u32) {
    record(id, 2);
    assert_eq!(CURRENT.with(|slot| slot.replace(id)), 0);
}

pub fn take() -> u32 {
    let id = CURRENT.with(|slot| slot.take());
    assert_ne!(id, 0);
    id
}

// Triggered after the last client status. Publish only a complete file.
pub fn snapshot() {
    let path = std::env::var_os("RX10_STAGES").unwrap();
    let partial = std::path::Path::new(&path).with_extension("partial");
    let mut file = std::io::BufWriter::new(std::fs::File::create_new(&partial).unwrap());
    for row in TABLE.get().unwrap() {
        assert_ne!(row.0[SUBMITTED].load(Acquire), 0);
        for value in &row.0 {
            file.write_all(&value.load(Acquire).to_le_bytes()).unwrap();
        }
    }
    file.flush().unwrap();
    std::fs::rename(partial, path).unwrap();
}
