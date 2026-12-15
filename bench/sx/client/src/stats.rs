//! Linux process counters and a fixed-memory latency distribution.
#[cfg(feature = "scheduler-stats")]
mod scheduler;

use crate::{Config, Result};
use serde_json::{Value, json};
use std::{fs, process::Command};

// Use the upper end of each bucket, as in SX's three-digit HDR histogram.
// Exact through 2047 ns, then 1024 buckets per power of two, up to 60 s.
pub struct Latency {
    bins: Box<[u64]>,
    pub calls: u64,
}

impl Latency {
    pub fn new() -> Self {
        Self {
            bins: vec![0; 27 * 1024].into_boxed_slice(),
            calls: 0,
        }
    }

    pub fn add(&mut self, ns: u64) {
        let ns = ns.clamp(1, 60_000_000_000);
        let shift = ns.ilog2().saturating_sub(10) as usize;
        self.bins[shift * 1024 + (ns >> shift) as usize] += 1;
        self.calls += 1;
    }

    fn micros(&self, permille: u64) -> f64 {
        let target = (self.calls * permille).div_ceil(1000);
        let mut seen = 0;
        for (i, n) in self.bins.iter().enumerate() {
            seen += n;
            if seen >= target {
                let shift = (i / 1024).saturating_sub(1);
                let ns = (((i - shift * 1024 + 1) as u64) << shift) - 1;
                return ns as f64 / 1000.0;
            }
        }
        unreachable!("count exceeds histogram")
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "snapshot local counters between phases without yielding to RPC tasks"
)]
fn ticks(pid: &str) -> Result<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
    let mut fields = stat
        .rsplit_once(')')
        .ok_or("bad proc stat")?
        .1
        .split_whitespace();
    let user: u64 = fields.nth(11).ok_or("missing utime")?.parse()?;
    Ok(user + fields.next().ok_or("missing stime")?.parse::<u64>()?)
}

#[expect(
    clippy::disallowed_methods,
    reason = "read procfs once all RPC tasks have exited"
)]
fn memory(pid: &str, key: &str) -> Result<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/status"))?;
    let field = stat
        .lines()
        .find_map(|s| s.strip_prefix(key))
        .ok_or("missing proc status")?;
    Ok(field
        .trim()
        .strip_suffix(" kB")
        .ok_or("expected kB")?
        .trim()
        .parse()?)
}

#[expect(
    clippy::disallowed_methods,
    reason = "snapshot local counters between phases without yielding to RPC tasks"
)]
fn allocations(path: &str) -> Result<[u64; 2]> {
    let raw: [u8; 16] = fs::read(path)?
        .try_into()
        .map_err(|_| "invalid allocation file")?;
    Ok([
        u64::from_le_bytes(raw[..8].try_into()?),
        u64::from_le_bytes(raw[8..].try_into()?),
    ])
}

pub struct Snapshot {
    #[cfg(feature = "scheduler-stats")]
    thread: scheduler::ThreadStats,
    own: u64,
    server: Option<u64>,
    client_alloc: Option<[u64; 2]>,
    server_alloc: Option<[u64; 2]>,
}

impl Snapshot {
    pub fn take(cfg: &Config) -> Result<Self> {
        Ok(Self {
            #[cfg(feature = "scheduler-stats")]
            thread: scheduler::ThreadStats::take()?,
            own: ticks("self")?,
            server: cfg.pid.map(|p| ticks(&p.to_string())).transpose()?,
            client_alloc: cfg.client_alloc.as_deref().map(allocations).transpose()?,
            server_alloc: cfg.server_alloc.as_deref().map(allocations).transpose()?,
        })
    }

    pub fn report(&self, end: &Self, cfg: &Config, hist: &Latency, seconds: f64) -> Result<Value> {
        if hist.calls == 0 {
            return Err("empty window".into());
        }
        let calls = hist.calls as f64;
        let clk = Command::new("getconf").arg("CLK_TCK").output()?;
        let hz: f64 = std::str::from_utf8(&clk.stdout)?.trim().parse()?;
        let cpu = (end.own - self.own) as f64 / hz;
        let mut row = json!({
            "conns": cfg.conns, "depth": cfg.depth, "threads": 1,
            "in_flight": cfg.conns * cfg.depth, "calls": hist.calls, "errors": 0,
            "seconds": seconds, "warmup": cfg.warmup.as_secs_f64(), "calls_per_s": calls / seconds,
            "p50_us": hist.micros(500), "p99_us": hist.micros(990), "p999_us": hist.micros(999),
            "loadgen_cpu_s": cpu, "client_cpu_us_per_call": cpu * 1e6 / calls,
            "client_rss_kb": memory("self", "VmRSS:")?, "client_hwm_kb": memory("self", "VmHWM:")?,
            "payload_bytes": cfg.message.len(), "framed_bytes_per_direction": cfg.message.len() + 5
        });
        #[cfg(feature = "scheduler-stats")]
        {
            row["client_thread"] = self.thread.delta(&end.thread)?;
        }
        if let (Some(pid), Some(a), Some(b)) = (cfg.pid, self.server, end.server) {
            let cpu = (b - a) as f64 / hz;
            row["server_cpu_s"] = cpu.into();
            row["server_cpu_us_per_call"] = (cpu * 1e6 / calls).into();
            row["server_rss_kb"] = memory(&pid.to_string(), "VmRSS:")?.into();
            row["server_hwm_kb"] = memory(&pid.to_string(), "VmHWM:")?.into();
        }
        for (prefix, first, last) in [
            ("client_", self.client_alloc, end.client_alloc),
            ("", self.server_alloc, end.server_alloc),
        ] {
            if let (Some(a), Some(b)) = (first, last) {
                if b[0] <= a[0] || b[1] <= a[1] {
                    return Err("inactive allocation counter".into());
                }
                row[format!("{prefix}allocs_per_call")] = ((b[0] - a[0]) as f64 / calls).into();
                row[format!("{prefix}alloc_bytes_per_call")] =
                    ((b[1] - a[1]) as f64 / calls).into();
            }
        }
        for (key, value) in &cfg.tags {
            if row.get(key).is_some() {
                return Err("tag would overwrite measurement".into());
            }
            row[key] = value.clone();
        }
        Ok(row)
    }
}

#[test]
fn percentiles_use_nearest_rank_and_upper_bucket_edges() {
    let mut h = Latency::new();
    for _ in 0..500 {
        h.add(2047);
    }
    for _ in 0..490 {
        h.add(2048);
    }
    for _ in 0..9 {
        h.add(4096);
    }
    h.add(60_000_000_000);
    assert_eq!(h.micros(500), 2.047);
    assert_eq!(h.micros(990), 2.049);
    assert_eq!(h.micros(999), 4.099);
}
