//! Matched generated pbrs and Tonic clients for the SX loopback harness.
mod args;
mod driver;
mod stats;
#[cfg(test)]
mod tests;

use args::{Config, Kind};
use driver::Client;
use stats::{Latency, Snapshot};
use std::{
    cell::{Cell, RefCell},
    error::Error,
    rc::Rc,
    time::{Duration, Instant},
};
use tokio::task::{JoinSet, LocalSet};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Warmup,
    Measure,
    Drain,
}

struct Window {
    phase: Cell<Phase>,
    ready: Cell<usize>,
    latency: RefCell<Latency>,
}

struct Slot {
    window: Rc<Window>,
    expected: Rc<Vec<u8>>,
    output: Vec<u8>,
    warmed: bool,
    measured: bool,
}

impl Slot {
    fn active(&self) -> bool {
        self.window.phase.get() != Phase::Drain
    }

    fn record(&mut self, start: Instant) -> Result<()> {
        if self.output != *self.expected {
            return Err("decoded echo differs from the input".into());
        }
        self.output.clear();
        match self.window.phase.get() {
            Phase::Warmup if !self.warmed => {
                self.warmed = true;
                self.window.ready.set(self.window.ready.get() + 1);
            }
            Phase::Measure => {
                self.measured = true;
                self.window
                    .latency
                    .borrow_mut()
                    .add(start.elapsed().as_nanos() as u64);
            }
            _ => {}
        }
        Ok(())
    }
}

// A failure in any slot aborts the run, even during warmup and after the timer.
async fn interval(tasks: &mut JoinSet<Result<()>>, duration: Duration) -> Result<()> {
    tokio::select! {
        early = tasks.join_next() => {
            let completed = early.ok_or("no slots")?;
            completed??;
            Err("slot ended prematurely".into())
        }
        _ = tokio::time::sleep(duration) => Ok(()),
    }
}

async fn run(cfg: &Config) -> Result<serde_json::Value> {
    let window = Rc::new(Window {
        phase: Cell::new(Phase::Warmup),
        ready: Cell::new(0),
        latency: RefCell::new(Latency::new()),
    });
    let mut tasks = JoinSet::new();
    let init = Instant::now();
    for _ in 0..cfg.conns {
        let channel = Client::connect(cfg).await?;
        for _ in 0..cfg.depth {
            let slot = Slot {
                window: Rc::clone(&window),
                expected: Rc::clone(&cfg.message),
                output: Vec::with_capacity(cfg.message.len()),
                warmed: false,
                measured: false,
            };
            tasks.spawn_local(channel.clone().drive(cfg.kind, slot));
        }
    }
    let remaining = cfg
        .warmup
        .checked_sub(init.elapsed())
        .ok_or("connecting exceeded warmup")?;
    interval(&mut tasks, remaining).await?;
    if window.ready.get() != cfg.conns * cfg.depth {
        return Err("warmup ended before every slot received a reply".into());
    }
    let before = Snapshot::take(cfg)?;
    let start = Instant::now();
    window.phase.set(Phase::Measure);
    interval(&mut tasks, cfg.seconds).await?;
    window.phase.set(Phase::Drain);
    let elapsed = start.elapsed().as_secs_f64();
    let after = Snapshot::take(cfg)?;
    while let Some(task) = tasks.join_next().await {
        task??;
    }
    before.report(&after, cfg, &window.latency.borrow(), elapsed)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cfg = Config::parse()?;
    let limit = cfg.warmup + cfg.seconds + Duration::from_secs(5);
    let result = LocalSet::new()
        .run_until(tokio::time::timeout(limit, run(&cfg)))
        .await??;
    println!("{result}");
    Ok(())
}
