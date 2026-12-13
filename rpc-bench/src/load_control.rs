//! Measure the open-loop scheduler with an immediately ready future and no peer.

use crate::load::{LoadConfig, LoadDistribution, LoadGenerator};
use std::collections::BTreeSet;

// Keep the shared load parser's numeric validation. This role has no transport,
// payload, tracing or endpoint options. Reject typos instead of ignoring them.
pub(super) fn schedule(args: &[String], opts: &super::LoadCliArgs) -> Result<LoadConfig, String> {
    let mut seen = BTreeSet::new();
    let mut rest = args[2..].iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        let (name, value) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (arg, rest.next()),
        };
        if !matches!(
            name,
            "--rate"
                | "--rpc-count"
                | "--max-in-flight"
                | "--duration-secs"
                | "--distribution"
                | "--seed"
        ) {
            return Err(format!("unsupported load-control option {name}"));
        }
        if !seen.insert(name) {
            return Err(format!("duplicate {name}"));
        }
        if value.is_none_or(|v| v.is_empty() || v.starts_with('-')) {
            return Err(format!("missing value for {name}"));
        }
    }
    if opts.rate.is_none() || opts.rpc_count.is_none() {
        return Err("load-control requires --rate and --rpc-count".into());
    }
    let cfg = super::load_config(opts);
    if cfg.distribution == LoadDistribution::Closed {
        return Err("load-control requires constant or poisson arrivals".into());
    }
    if cfg.distribution != LoadDistribution::Poisson && opts.seed.is_some() {
        return Err("--seed requires --distribution=poisson".into());
    }
    if cfg.max_in_flight > tokio::sync::Semaphore::MAX_PERMITS {
        return Err("--max-in-flight exceeds the semaphore limit".into());
    }
    Ok(cfg)
}

pub(super) async fn run(cfg: LoadConfig) -> Result<(), String> {
    let record = LoadGenerator::new(cfg.clone())
        .run(|| std::future::ready(Ok(())))
        .await;

    // The control is deliberately not an RpcMetrics record. No requests were
    // sent. Preserve observed counts even when the requested run fell short.
    let report = serde_json::json!({
        "kind": "generator_control",
        "distribution": cfg.distribution.to_string(),
        "rate": cfg.rate_qps,
        "seed": (cfg.distribution == LoadDistribution::Poisson).then_some(cfg.seed),
        "max_in_flight": cfg.max_in_flight,
        "window_secs": cfg.duration.as_secs_f64(),
        "elapsed_nanos": record.duration.as_nanos(),
        "requested_tasks": cfg.max_calls,
        "offered_tasks": record.offered_calls,
        "dispatched_tasks": record.dispatched_calls,
        "completed_tasks": record.completed_calls,
        "failed_tasks": record.failed_calls,
        "rejected_tasks": record.rejected_calls,
        "unfinished_tasks": record.unfinished_calls,
        "first_unoffered_ns": record.first_unoffered_ns,
        "scheduling_lag_nanos": record.scheduling_lag_summary(),
    });
    println!("{report}");
    super::require_load_success(&record, cfg.max_calls)
}
