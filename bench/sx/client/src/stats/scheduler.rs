//! Linux counters for the one client event-loop thread. The scheduler
//! reports time on CPU and runnable time waiting for CPU, both in ns.
//! Neither includes the time blocked waiting for an RPC response.
use crate::Result;
use serde_json::{Value, json};
use std::fs;

pub(super) struct ThreadStats {
    runtime_ns: u64,
    wait_ns: u64,
    slices: u64,
    voluntary: u64,
    involuntary: u64,
}

impl ThreadStats {
    #[expect(
        clippy::disallowed_methods,
        reason = "snapshot procfs without yielding between the benchmark phases"
    )]
    pub(super) fn take() -> Result<Self> {
        Self::parse(
            &fs::read_to_string("/proc/thread-self/schedstat")?,
            &fs::read_to_string("/proc/thread-self/status")?,
        )
    }

    fn parse(schedule: &str, status: &str) -> Result<Self> {
        let mut counters = schedule.split_whitespace();
        let mut next =
            || -> Result<u64> { Ok(counters.next().ok_or("incomplete schedstat")?.parse()?) };
        let switches = |prefix: &str| -> Result<u64> {
            Ok(status
                .lines()
                .find_map(|line| line.strip_prefix(prefix))
                .ok_or("missing context-switch count")?
                .trim()
                .parse()?)
        };
        Ok(Self {
            runtime_ns: next()?,
            wait_ns: next()?,
            slices: next()?,
            voluntary: switches("voluntary_ctxt_switches:")?,
            involuntary: switches("nonvoluntary_ctxt_switches:")?,
        })
    }

    pub(super) fn delta(&self, end: &Self) -> Result<Value> {
        let diff = |a: u64, b: u64| b.checked_sub(a).ok_or("thread counter regressed");
        let runtime_ns = diff(self.runtime_ns, end.runtime_ns)?;
        if runtime_ns == 0 {
            return Err("no CPU time recorded by Linux schedstat".into());
        }
        Ok(json!({
            "runtime_ns": runtime_ns,
            "wait_ns": diff(self.wait_ns, end.wait_ns)?,
            "slices": diff(self.slices, end.slices)?,
            "voluntary": diff(self.voluntary, end.voluntary)?,
            "involuntary": diff(self.involuntary, end.involuntary)?,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str =
        "Name:\tclient\nnonvoluntary_ctxt_switches:\t3\nvoluntary_ctxt_switches:\t7\n";

    #[test]
    fn reports_window_deltas_even_when_wait_time_is_zero() {
        let start = ThreadStats::parse("15 2 3\n", STATUS).unwrap();
        let end = ThreadStats::parse(
            "40 2 9\n",
            "voluntary_ctxt_switches: 11\nnonvoluntary_ctxt_switches: 5\n",
        )
        .unwrap();
        assert_eq!(
            start.delta(&end).unwrap(),
            json!({
                "runtime_ns": 25, "wait_ns": 0, "slices": 6,
                "voluntary": 4, "involuntary": 2,
            })
        );
    }

    #[test]
    fn rejects_bad_missing_stale_or_regressing_counters() {
        for bad in ["", "1 2", "1 -2 3", "0 x 1"] {
            assert!(ThreadStats::parse(bad, STATUS).is_err());
        }
        assert!(ThreadStats::parse("1 2 3", "nonvoluntary_ctxt_switches: 2").is_err());
        let start = ThreadStats::parse("1 2 3", STATUS).unwrap();
        for bad in ["1 3 4", "0 2 3", "2 1 3", "2 2 1"] {
            assert!(
                start
                    .delta(&ThreadStats::parse(bad, STATUS).unwrap())
                    .is_err()
            );
        }
    }
}
