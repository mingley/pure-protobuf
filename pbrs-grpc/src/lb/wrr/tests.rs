use super::{Pick, StaticStride, WeightedRoundRobin};
use crate::orca::OrcaLoadReport;
use crate::resolver::ResolvedAddress;
use crate::service_config::WeightedRoundRobinConfig;
use std::time::Duration;

fn tcp(n: u8) -> ResolvedAddress {
    ResolvedAddress::Tcp(format!("10.0.0.{n}:80").parse().expect("addr"))
}

fn down() -> crate::status::Status {
    crate::status::Status::unavailable("down")
}

fn report(utilization: f64, qps: f64) -> OrcaLoadReport {
    let mut r = OrcaLoadReport::new();
    r.set_application_utilization(utilization);
    r.set_rps_fractional(qps);
    r
}

fn fast_config() -> WeightedRoundRobinConfig {
    WeightedRoundRobinConfig {
        blackout_period: Duration::ZERO,
        weight_update_period: Duration::from_millis(100),
        ..WeightedRoundRobinConfig::default()
    }
}

#[test]
fn equal_shares_visit_every_endpoint_once_per_pass() {
    for n in [1, 2, 3, 17, 129] {
        let mut schedule = StaticStride::new(&vec![3.25; n]);
        assert!(schedule.strides.is_empty());
        for _ in 0..16 {
            let mut picked = (0..n).map(|_| schedule.pick()).collect::<Vec<_>>();
            picked.sort_unstable();
            assert!(picked.into_iter().eq(0..n));
        }
    }
}

#[test]
fn variable_shares_track_weights_and_extreme_values_make_progress() {
    let weights = [1.0, 3.0, 8.0, 20.0, 32.0];
    let mut actual = [0u64; 5];
    let mut schedule = StaticStride::new(&weights);
    for _ in 0..64_000 {
        actual[schedule.pick()] += 1;
    }
    for (count, weight) in actual.into_iter().zip(weights) {
        assert!(
            (count as f64 - 1_000.0 * weight).abs() <= 2.0,
            "{weight} selected {count} times"
        );
    }
    for w in [f64::MAX, f64::MIN_POSITIVE, f64::from_bits(2)] {
        let mut schedule = StaticStride::new(&[w, w / 2.0]);
        let top = (0..90).filter(|_| schedule.pick() == 0).count();
        assert!((59..=61).contains(&top), "{top}");
    }
}

#[tokio::test(start_paused = true)]
async fn unknown_weight_uses_mean_even_for_large_reports() {
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1), tcp(2), tcp(3)]).await;
    for n in [1, 2] {
        wrr.note_orca_report(&tcp(n), &report(1.0, f64::MAX), false)
            .await;
    }
    let mut seen = [0usize; 3];
    for _ in 0..30 {
        match wrr.pick().await {
            Pick::Use(addr) if addr == tcp(1) => seen[0] += 1,
            Pick::Use(addr) if addr == tcp(2) => seen[1] += 1,
            Pick::Use(addr) if addr == tcp(3) => seen[2] += 1,
            other => panic!("unexpected pick: {other:?}"),
        }
    }
    assert_eq!(seen, [10; 3]);
}

#[test]
fn each_stride_tracks_its_share_across_starting_phases() {
    // Over n visits a stride serves either floor(n * share) or its
    // ceiling. The extreme phases also exercise fixed-point overflow.
    for phase in [0, 1, 0x5f37_7a15_8b9d_2a3e, u64::MAX] {
        for numerator in [1u64, 2, 7, 13, 63, 64] {
            let mut step = super::Stride::new(numerator as f64, 64.0, phase);
            let mut hits = 0u64;
            for visits in 1u64..=512 {
                hits += u64::from(step.due());
                assert!((64 * hits).abs_diff(visits * numerator) < 64);
            }
        }
    }
}

#[test]
fn schedule_spreads_proportionally() {
    // 3:1 weights over 400 picks stay within a tight band.
    let mut schedule = StaticStride::new(&[3.0, 1.0]);
    let mut hits = [0u32; 2];
    for _ in 0..400 {
        hits[schedule.pick()] += 1;
    }
    assert!(hits[0] >= 280 && hits[0] <= 320, "hits: {hits:?}");
    assert_eq!(hits[0] + hits[1], 400);
}

#[test]
fn schedule_smooths_bursts() {
    // No member waits more than its period: with 3:1 weights the
    // light member appears at least every 5 picks.
    let mut schedule = StaticStride::new(&[3.0, 1.0]);
    let mut gap = 0;
    for _ in 0..40 {
        if schedule.pick() == 1 {
            gap = 0;
        } else {
            gap += 1;
            assert!(gap <= 5, "long gap without the light member");
        }
    }
}

#[tokio::test]
async fn no_reports_behaves_as_round_robin() {
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1), tcp(2)]).await;
    let mut seen = [0u32; 2];
    for _ in 0..20 {
        match wrr.pick().await {
            Pick::Use(a) if a == tcp(1) => seen[0] += 1,
            Pick::Use(a) if a == tcp(2) => seen[1] += 1,
            other => panic!("unexpected pick: {other:?}"),
        }
    }
    assert_eq!(seen, [10, 10]);
}

#[tokio::test]
async fn weights_converge_to_reported_ratio() {
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1), tcp(2)]).await;
    // Equal QPS, 3x utilization gap: endpoint 2 weighs 3x endpoint 1.
    wrr.note_orca_report(&tcp(1), &report(0.9, 100.0), false)
        .await;
    wrr.note_orca_report(&tcp(2), &report(0.3, 100.0), false)
        .await;
    let mut hits = [0u32; 2];
    for _ in 0..400 {
        match wrr.pick().await {
            Pick::Use(a) if a == tcp(1) => hits[0] += 1,
            Pick::Use(a) if a == tcp(2) => hits[1] += 1,
            other => panic!("unexpected pick: {other:?}"),
        }
    }
    assert!(hits[1] >= 280 && hits[1] <= 320, "hits: {hits:?}");
    let stats = wrr.stats().await;
    assert_eq!(stats.reports_accepted, 2);
    assert_eq!(stats.reports_ignored, 0);
    assert!(stats.scheduler_rebuilds >= 1);
}

#[tokio::test(start_paused = true)]
async fn rejoining_between_picks_clears_the_old_schedule() {
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1), tcp(2)]).await;
    wrr.note_orca_report(&tcp(1), &report(0.9, 100.0), false)
        .await;
    wrr.note_orca_report(&tcp(2), &report(0.1, 100.0), false)
        .await;
    let _ = wrr.pick().await;
    wrr.update(vec![tcp(1)]).await;
    wrr.update(vec![tcp(1), tcp(2)]).await;

    // Only the first member retains its report, so A58 falls back to
    // equal weights even before the periodic scheduler refresh.
    let mut rejoined = 0;
    for _ in 0..20 {
        if matches!(wrr.pick().await, Pick::Use(addr) if addr == tcp(2)) {
            rejoined += 1;
        }
    }
    assert_eq!(rejoined, 10);
    assert_eq!(wrr.stats().await.scheduler_rebuilds, 2);
}

#[tokio::test]
async fn single_weighted_endpoint_stays_round_robin() {
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1), tcp(2)]).await;
    wrr.note_orca_report(&tcp(1), &report(0.1, 100.0), false)
        .await;
    let mut seen = [0u32; 2];
    for _ in 0..20 {
        match wrr.pick().await {
            Pick::Use(a) if a == tcp(1) => seen[0] += 1,
            Pick::Use(a) if a == tcp(2) => seen[1] += 1,
            other => panic!("unexpected pick: {other:?}"),
        }
    }
    assert_eq!(seen, [10, 10]);
}

#[tokio::test(start_paused = true)]
async fn sparse_calls_keep_their_shares_across_weight_refreshes() {
    let config = fast_config();
    let period = config.weight_update_period;
    let wrr = WeightedRoundRobin::with_config(config);
    let peers = [tcp(1), tcp(2)];
    wrr.update(peers.to_vec()).await;
    wrr.note_orca_report(&peers[0], &report(0.25, 100.0), false)
        .await;
    wrr.note_orca_report(&peers[1], &report(1.0, 100.0), false)
        .await;

    // A full stride cycle serves four calls on peer 1 and one on peer 2,
    // even when each pick is the first after a refresh.
    for _ in 0..20 {
        let mut light = 0;
        for _ in 0..5 {
            tokio::time::advance(period).await;
            match wrr.pick().await {
                Pick::Use(addr) => light += usize::from(addr == peers[1]),
                other => panic!("unexpected pick: {other:?}"),
            }
        }
        assert_eq!(light, 1);
    }
    assert_eq!(wrr.stats().await.scheduler_rebuilds, 100);
}

#[tokio::test(start_paused = true)]
async fn changing_reports_share_the_interval_but_health_remains_immediate() {
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1), tcp(2)]).await;
    for n in [1, 2] {
        wrr.note_orca_report(&tcp(n), &report(0.5, 100.0), false)
            .await;
    }
    for i in 0..100 {
        let _ = wrr.pick().await;
        wrr.note_orca_report(
            &tcp(1),
            &report(if i % 2 == 0 { 0.9 } else { 0.1 }, 100.0),
            false,
        )
        .await;
    }
    assert_eq!(wrr.stats().await.scheduler_rebuilds, 1);
    tokio::time::advance(Duration::from_millis(99)).await;
    let _ = wrr.pick().await;
    assert_eq!(wrr.stats().await.scheduler_rebuilds, 1);
    tokio::time::advance(Duration::from_millis(1)).await;
    let mut hit = 0;
    for _ in 0..60 {
        if matches!(wrr.pick().await,Pick::Use(addr) if addr==tcp(1)) {
            hit += 1;
        }
    }
    assert!(
        (49..=51).contains(&hit),
        "expected five of six picks, got {hit}/60"
    );
    assert_eq!(wrr.stats().await.scheduler_rebuilds, 2);
    wrr.note_health(&tcp(1), super::HealthSignal::Unhealthy)
        .await;
    for _ in 0..60 {
        assert!(matches!(wrr.pick().await,Pick::Use(addr) if addr==tcp(2)));
    }
    assert_eq!(wrr.stats().await.scheduler_rebuilds, 3);
    wrr.note_health_gone(&tcp(1)).await;
    let _ = wrr.pick().await;
    assert_eq!(wrr.stats().await.scheduler_rebuilds, 4);
}

#[tokio::test(start_paused = true)]
async fn expired_backoff_rejoins_before_the_next_weight_refresh() {
    let wrr = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
        weight_update_period: Duration::from_secs(120),
        ..fast_config()
    });
    wrr.update(vec![tcp(1), tcp(2)]).await;
    wrr.note_failure(&tcp(1), down()).await;
    for _ in 0..20 {
        assert!(matches!(wrr.pick().await,Pick::Use(addr) if addr==tcp(2)));
    }
    assert_eq!(wrr.stats().await.scheduler_rebuilds, 1);
    tokio::time::advance(Duration::from_secs(3)).await;
    let a = wrr.pick().await;
    let b = wrr.pick().await;
    assert!(matches!((a,b),(Pick::Use(first),Pick::Use(second)) if first!=second));
    assert_eq!(wrr.stats().await.scheduler_rebuilds, 2);
}
#[tokio::test(start_paused = true)]
async fn returning_endpoint_blacks_out_its_stale_report_until_a_fresh_one_matures() {
    let blackout = Duration::from_secs(2);
    let wrr = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
        blackout_period: blackout,
        ..fast_config()
    });
    wrr.update(vec![tcp(1), tcp(2)]).await;
    wrr.note_orca_report(&tcp(1), &report(0.5, 100.0), false)
        .await;
    tokio::time::advance(blackout).await;
    assert_eq!(wrr.weights_snapshot().await[0].1, 200.0);
    wrr.note_failure(&tcp(1), down()).await;
    wrr.note_success(&tcp(1)).await;
    tokio::time::advance(blackout).await;
    assert_eq!(wrr.weights_snapshot().await[0].1, 0.0);
    wrr.note_orca_report(&tcp(1), &report(1.0, 100.0), false)
        .await;
    assert_eq!(wrr.weights_snapshot().await[0].1, 0.0);
    tokio::time::advance(blackout).await;
    assert_eq!(wrr.weights_snapshot().await[0].1, 100.0);
}

#[tokio::test(start_paused = true)]
async fn idle_redial_and_health_recovery_restart_blackout() {
    use super::HealthSignal;

    let blackout = Duration::from_secs(2);
    let wrr = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
        blackout_period: blackout,
        ..fast_config()
    });
    let peers = [tcp(1), tcp(2)];
    wrr.update(peers.to_vec()).await;
    let addr = &peers[0];
    let load = report(0.25, 100.0);
    wrr.note_orca_report(addr, &load, false).await;
    wrr.note_orca_report(&peers[1], &report(1.0, 100.0), false)
        .await;
    tokio::time::advance(blackout).await;
    let _ = wrr.pick().await;
    wrr.update(peers.to_vec()).await;
    wrr.note_health(addr, HealthSignal::Healthy).await;
    assert_eq!(wrr.weights_snapshot().await[0].1, 400.0);

    // An idle close followed by a successful dial has no failure callback.
    wrr.note_success(addr).await;
    assert_eq!(wrr.weights_snapshot().await[0].1, 0.0);
    let _ = wrr.pick().await;
    assert_eq!(wrr.stats().await.scheduler_rebuilds, 2);
    wrr.note_orca_report(addr, &load, false).await;
    tokio::time::advance(blackout).await;
    assert_eq!(wrr.weights_snapshot().await[0].1, 400.0);

    wrr.note_health(addr, HealthSignal::Unhealthy).await;
    wrr.note_health(addr, HealthSignal::Healthy).await;
    assert_eq!(wrr.weights_snapshot().await[0].1, 0.0);
}

#[tokio::test]
async fn blackout_holds_new_weights() {
    let config = WeightedRoundRobinConfig {
        blackout_period: Duration::from_secs(60),
        weight_update_period: Duration::from_millis(100),
        ..WeightedRoundRobinConfig::default()
    };
    let wrr = WeightedRoundRobin::with_config(config);
    wrr.update(vec![tcp(1), tcp(2)]).await;
    wrr.note_orca_report(&tcp(1), &report(0.9, 100.0), false)
        .await;
    wrr.note_orca_report(&tcp(2), &report(0.1, 100.0), false)
        .await;
    // Blacked out: both read 0, so picks split evenly.
    for (_, weight) in wrr.weights_snapshot().await {
        assert_eq!(weight, 0.0);
    }
    let mut seen = [0u32; 2];
    for _ in 0..20 {
        match wrr.pick().await {
            Pick::Use(a) if a == tcp(1) => seen[0] += 1,
            Pick::Use(a) if a == tcp(2) => seen[1] += 1,
            other => panic!("unexpected pick: {other:?}"),
        }
    }
    assert_eq!(seen, [10, 10]);
}

#[tokio::test]
async fn per_call_ignored_while_oob_enabled() {
    let config = WeightedRoundRobinConfig {
        enable_oob_load_report: true,
        blackout_period: Duration::ZERO,
        ..WeightedRoundRobinConfig::default()
    };
    let wrr = WeightedRoundRobin::with_config(config);
    wrr.update(vec![tcp(1)]).await;
    wrr.note_orca_report(&tcp(1), &report(0.5, 100.0), false)
        .await;
    assert_eq!(wrr.weights_snapshot().await[0].1, 0.0);
    wrr.note_orca_report(&tcp(1), &report(0.5, 100.0), true)
        .await;
    assert!(wrr.weights_snapshot().await[0].1 > 0.0);
    let stats = wrr.stats().await;
    assert_eq!(stats.reports_accepted, 1);
    assert_eq!(stats.reports_ignored, 1);
}

#[tokio::test]
async fn error_penalty_downweights_errors() {
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1), tcp(2)]).await;
    let mut err = report(0.5, 100.0);
    err.set_eps(50.0);
    wrr.note_orca_report(&tcp(1), &err, false).await;
    wrr.note_orca_report(&tcp(2), &report(0.5, 100.0), false)
        .await;
    // Penalty 1.0: endpoint 1 utilization doubles (0.5 + 50/100),
    // so it weighs half of endpoint 2.
    let snap = wrr.weights_snapshot().await;
    assert!((snap[0].1 * 2.0 - snap[1].1).abs() < 1e-6, "snap: {snap:?}");
}

#[tokio::test]
async fn unhealthy_leaves_scheduler_and_rejoins() {
    use super::HealthSignal;
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1), tcp(2)]).await;
    wrr.note_health(&tcp(1), HealthSignal::Unhealthy).await;
    for _ in 0..6 {
        assert!(matches!(wrr.pick().await, Pick::Use(a) if a == tcp(2)));
    }
    wrr.note_health(&tcp(1), HealthSignal::Healthy).await;
    let mut seen = false;
    for _ in 0..10 {
        if matches!(wrr.pick().await, Pick::Use(a) if a == tcp(1)) {
            seen = true;
        }
    }
    assert!(seen, "healthy address rejoins the scheduler");
}

#[tokio::test]
async fn failure_backs_off_then_rejoins() {
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1), tcp(2)]).await;
    wrr.note_failure(&tcp(1), down()).await;
    for _ in 0..6 {
        assert!(matches!(wrr.pick().await, Pick::Use(a) if a == tcp(2)));
    }
}

async fn select(wrr: &std::sync::Arc<WeightedRoundRobin>) -> super::super::CallReports {
    let mut selection = super::super::Selection::default();
    let pick = wrr.pick_tracked(Some(&mut selection)).await;
    assert!(matches!(pick, Pick::Use(addr) if addr == tcp(1)));
    selection.reports
}

#[tokio::test]
async fn per_call_reports_stay_with_the_original_membership() {
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1)]).await;
    let old = select(&wrr).await.weighted.expect("old target");
    let sample = report(0.5, 5.0);
    wrr.update(Vec::new()).await;
    assert!(!old.record(&sample).await);
    wrr.update(vec![tcp(1)]).await;
    let current = select(&wrr).await.weighted.expect("new target");
    assert!(!old.record(&sample).await);
    wrr.update(vec![tcp(2), tcp(1)]).await;
    assert!(current.record(&sample).await);
    let stats = wrr.stats().await;
    assert_eq!((stats.reports_accepted, stats.reports_ignored), (1, 2));
}

#[tokio::test]
async fn stale_oob_pump_cannot_overwrite_or_release_its_successor() {
    let wrr = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
        enable_oob_load_report: true,
        ..fast_config()
    });
    wrr.update(vec![tcp(1)]).await;
    let (_, old) = select(&wrr).await.take_oob().expect("old pump");
    let retired = std::sync::Arc::downgrade(&old.member);
    assert!(select(&wrr).await.take_oob().is_none());
    wrr.update(Vec::new()).await;
    wrr.update(vec![tcp(1)]).await;
    let (_, current) = select(&wrr).await.take_oob().expect("new pump");
    let sample = report(0.5, 5.0);
    assert!(!old.publish(&sample).await);
    drop(old);
    assert!(retired.upgrade().is_none());
    assert!(select(&wrr).await.take_oob().is_none());
    assert!(current.publish(&sample).await);
    let pump = tokio::spawn(async move {
        let _lease = current;
        std::future::pending::<()>().await;
    });
    pump.abort();
    assert!(pump.await.expect_err("aborted").is_cancelled());
    assert!(select(&wrr).await.take_oob().is_some());
}

#[tokio::test(start_paused = true)]
async fn silent_oob_pumps_stop_when_the_member_or_child_is_removed() {
    let wrr = WeightedRoundRobin::with_config(WeightedRoundRobinConfig {
        enable_oob_load_report: true,
        ..fast_config()
    });
    wrr.update(vec![tcp(1)]).await;
    let (_, current) = select(&wrr).await.take_oob().expect("pump");
    let pump = tokio::spawn(async move { current.retired().await });
    wrr.update(vec![tcp(2), tcp(1)]).await;
    tokio::task::yield_now().await;
    assert!(!pump.is_finished());
    wrr.update(vec![tcp(2)]).await;
    tokio::time::timeout(Duration::from_secs(1), pump)
        .await
        .expect("membership removal wakes pump")
        .expect("pump exits");

    // A selection may still be waiting to dial at retirement.
    wrr.update(vec![tcp(1)]).await;
    let (_, delayed) = select(&wrr).await.take_oob().expect("replacement");
    drop(wrr);
    tokio::time::timeout(Duration::from_secs(1), delayed.retired())
        .await
        .expect("a delayed pump notices the dropped child");
}

#[tokio::test]
async fn oob_slot_claims_once() {
    let wrr = WeightedRoundRobin::with_config(fast_config());
    wrr.update(vec![tcp(1)]).await;
    assert!(wrr.note_oob_started(&tcp(1)).await);
    assert!(!wrr.note_oob_started(&tcp(1)).await);
    wrr.note_oob_gone(&tcp(1)).await;
    assert!(wrr.note_oob_started(&tcp(1)).await);
    assert!(!wrr.note_oob_started(&tcp(9)).await);
}
