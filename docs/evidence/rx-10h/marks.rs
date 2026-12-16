// Probe for one plaintext connection. Empty unless explicitly armed on the server.
use rustix::time::{clock_gettime, ClockId};
use std::cell::Cell;
use std::io::Write;
use std::sync::{OnceLock, atomic::{AtomicU64, Ordering::Relaxed}};

const N: usize = 7;
#[repr(align(64))]
struct Times([AtomicU64; N]);
static TABLE: OnceLock<Vec<Times>> = OnceLock::new();
thread_local! { static CURRENT: Cell<u32> = const { Cell::new(0) }; }

pub fn start(count: usize) {
    let rows = (0..count).map(|_| Times(std::array::from_fn(|_| AtomicU64::new(0)))).collect();
    assert!(TABLE.set(rows).is_ok());
}

pub fn record(id: u32, stage: usize) {
    if let Some(rows) = TABLE.get() {
        let t = clock_gettime(ClockId::MonotonicRaw);
        let ns = t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64;
        assert_eq!(id & 1, 1);
        let dest = &rows[id as usize / 2].0[stage];
        assert_eq!(dest.load(Relaxed), 0);
        dest.store(ns, Relaxed);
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
        for value in &row.0 {
            file.write_all(&value.load(Relaxed).to_le_bytes()).unwrap();
        }
    }
    file.flush().unwrap();
    std::fs::rename(partial, path).unwrap();
}
