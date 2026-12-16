// Inserted only in a private copy of Tokio, under task::coop.
// One native server connection. Producers run as separate tasks.
use std::cell::Cell;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

const FIELDS: usize = 14;
type Row = [u64; FIELDS];
static ROWS: OnceLock<Mutex<Vec<Row>>> = OnceLock::new();
static WAKES: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static POLL: [Cell<u64>; FIELDS] = const { [const { Cell::new(0) }; FIELDS] };
}

fn remaining() -> u64 {
    super::context::budget(|cell| cell.get().0)
        .unwrap()
        .unwrap()
        .into()
}

pub fn start(count: usize) {
    ROWS.set(Mutex::new(Vec::with_capacity(4 * count))).unwrap();
}

#[must_use]
pub struct Guard;

pub fn enter() -> Guard {
    assert!(!ACTIVE.replace(true));
    POLL.with(|r| {
        for c in r {
            c.set(0);
        }
        r[0].set(remaining());
    });
    Guard
}

impl Drop for Guard {
    fn drop(&mut self) {
        assert!(ACTIVE.replace(false));
        let row = POLL.with(|r| {
            r[1].set(remaining());
            std::array::from_fn(|i| r[i].get())
        });
        ROWS.get().unwrap().lock().unwrap().push(row);
    }
}

fn add(i: usize, n: u64) {
    POLL.with(|r| r[i].set(r[i].get() + n));
}

// Only committed charges, after made_progress. Identify the last one,
// including a zero-length receive that consumed a unit on clean EOF.
fn charge(kind: usize) {
    add(kind, 1);
    if remaining() == 0 {
        POLL.with(|r| r[13].set(kind as u64));
    }
}

pub fn io(write: bool, ready: bool) {
    if ACTIVE.get() {
        if ready {
            charge(if write { 3 } else { 2 });
        } else {
            add(if write { 7 } else { 6 }, 1);
        }
    }
}

pub fn receive(n: usize) {
    if ACTIVE.get() {
        charge(if n == 0 { 5 } else { 4 });
        add(8, n as u64);
    }
}

pub fn immediate(n: usize) {
    if ACTIVE.get() && n > 0 {
        add(9, 1);
    }
}

pub fn fallback(n: usize) {
    if ACTIVE.get() {
        add(10, n as u64);
    }
}

pub fn handler() {
    assert!(ACTIVE.get());
    add(11, 1);
    if remaining() == 0 {
        add(12, 1);
    }
}

pub fn wake(polling: bool) {
    // With a single connection, an in-poll wake outside this scope must
    // come from another thread. An idle wake has no known active owner.
    let kind = if !polling {
        2
    } else if ACTIVE.get() {
        0
    } else {
        1
    };
    WAKES[kind].fetch_add(1, Relaxed);
}

pub fn snapshot() {
    let path = std::path::PathBuf::from(std::env::var_os("RX_STEPS").unwrap());
    let tmp = path.with_extension("tmp");
    let mut output = std::io::BufWriter::new(std::fs::File::create(&tmp).unwrap());
    for w in &WAKES {
        output.write_all(&w.load(Relaxed).to_le_bytes()).unwrap();
    }
    for row in ROWS.get().unwrap().lock().unwrap().iter() {
        for n in row {
            output.write_all(&n.to_le_bytes()).unwrap();
        }
    }
    output.flush().unwrap();
    std::fs::rename(tmp, path).unwrap();
}
