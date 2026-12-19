use super::{ByteBudgetTracker, BytePermit, MessageLimits};
use crate::status::Code;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[test]
fn byte_budget_tracker_acquire_and_release() {
    let tracker = ByteBudgetTracker::with_limit(100);
    assert_eq!(tracker.limit(), Some(100));
    assert_eq!(tracker.allocated(), 0);
    assert_eq!(tracker.peak_allocated(), 0);
    assert_eq!(tracker.active_byte_permit_tokens(), 0);
    assert_eq!(tracker.peak_active_byte_permit_tokens(), 0);
    assert_eq!(tracker.available(), Some(100));
    assert!(tracker.is_quiescent());

    let p1 = tracker.acquire(40).expect("acquire 40");
    assert_eq!(p1.bytes(), 40);
    assert_eq!(tracker.allocated(), 40);
    assert_eq!(tracker.peak_allocated(), 40);
    assert_eq!(tracker.active_byte_permit_tokens(), 1);
    assert_eq!(tracker.peak_active_byte_permit_tokens(), 1);
    assert_eq!(tracker.available(), Some(60));
    assert!(!tracker.is_quiescent());

    {
        let p2 = tracker.acquire(50).expect("acquire 50");
        assert_eq!(tracker.allocated(), 90);
        assert_eq!(tracker.peak_allocated(), 90);
        assert_eq!(tracker.active_byte_permit_tokens(), 2);
        assert_eq!(tracker.peak_active_byte_permit_tokens(), 2);
        assert_eq!(tracker.available(), Some(10));

        let err = tracker.acquire(20).expect_err("exceed limit");
        assert_eq!(err.code(), Code::ResourceExhausted);
        assert_eq!(tracker.allocated(), 90);
        assert_eq!(tracker.peak_allocated(), 90);
        assert_eq!(tracker.active_byte_permit_tokens(), 2);

        drop(p2);
    }

    assert_eq!(tracker.allocated(), 40);
    assert_eq!(tracker.peak_allocated(), 90);
    assert_eq!(tracker.active_byte_permit_tokens(), 1);
    assert_eq!(tracker.peak_active_byte_permit_tokens(), 2);
    assert_eq!(tracker.available(), Some(60));

    p1.release();
    assert_eq!(tracker.allocated(), 0);
    assert_eq!(tracker.peak_allocated(), 90);
    assert_eq!(tracker.active_byte_permit_tokens(), 0);
    assert_eq!(tracker.peak_active_byte_permit_tokens(), 2);
    assert_eq!(tracker.available(), Some(100));
    assert!(tracker.is_quiescent());
    let reacquired = tracker.acquire(10).expect("below prior high-water mark");
    assert_eq!(tracker.peak_allocated(), 90);
    drop(reacquired);
}

#[test]
fn byte_budget_tracker_unlimited() {
    let tracker = ByteBudgetTracker::unlimited();
    assert_eq!(tracker.limit(), None);
    assert_eq!(tracker.available(), None);

    let p1 = tracker.acquire(1_000_000).expect("acquire large");
    assert_eq!(tracker.allocated(), 1_000_000);
    assert_eq!(tracker.peak_allocated(), 1_000_000);
    drop(p1);
    assert_eq!(tracker.allocated(), 0);
    assert_eq!(tracker.peak_allocated(), 1_000_000);
}

#[test]
fn byte_budget_peak_counts_overlapping_permits_and_rejects_overflow() {
    let tracker = ByteBudgetTracker::with_limit(100);
    let (ready_tx, ready_rx) = mpsc::channel();
    let mut releases = Vec::new();
    let mut workers = Vec::new();
    for _ in 0..2 {
        let (release_tx, release_rx) = mpsc::channel();
        releases.push(release_tx);
        let ready_tx = ready_tx.clone();
        let tracker = tracker.clone();
        workers.push(thread::spawn(move || {
            let _permit = tracker.acquire(40).expect("within byte budget");
            ready_tx.send(()).expect("announce held permit");
            release_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("release held permit");
        }));
    }
    for _ in 0..2 {
        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("both acquisitions must complete");
    }
    assert_eq!(tracker.allocated(), 80);
    assert_eq!(tracker.peak_allocated(), 80);
    assert_eq!(tracker.active_byte_permit_tokens(), 2);
    assert_eq!(tracker.peak_active_byte_permit_tokens(), 2);
    for release in releases {
        release.send(()).expect("release worker");
    }
    for worker in workers {
        worker.join().expect("worker completed");
    }
    assert_eq!(tracker.allocated(), 0);
    assert_eq!(tracker.peak_allocated(), 80);
    assert_eq!(tracker.active_byte_permit_tokens(), 0);
    assert_eq!(tracker.peak_active_byte_permit_tokens(), 2);

    let unlimited = ByteBudgetTracker::unlimited();
    let max = unlimited
        .acquire(usize::MAX)
        .expect("largest representable count");
    let err = unlimited
        .acquire(1)
        .expect_err("counter overflow must reject");
    assert_eq!(err.code(), Code::ResourceExhausted);
    assert_eq!(unlimited.allocated(), usize::MAX);
    assert_eq!(unlimited.peak_allocated(), usize::MAX);
    assert_eq!(unlimited.active_byte_permit_tokens(), 1);
    drop(max);
    assert_eq!(unlimited.allocated(), 0);
    assert_eq!(unlimited.peak_allocated(), usize::MAX);
    assert_eq!(unlimited.active_byte_permit_tokens(), 0);
}

// Model the old fetch_add/rollback sequence at its dangerous scheduling
// point. The overlapping public acquire demonstrates what another thread
// could observe between those operations, without relying on a race test.
#[test]
fn overflow_rollback_counterfactual_publishes_a_false_byte_balance() {
    let tracker = ByteBudgetTracker::unlimited();
    let held = tracker.acquire(usize::MAX - 1).expect("initial permit");
    assert_eq!(
        tracker.acquire(2).expect_err("overflow").code(),
        Code::ResourceExhausted
    );
    assert_eq!(tracker.allocated(), usize::MAX - 1);

    // Old implementation: overflow wraps the shared counter to zero.
    assert_eq!(
        tracker.inner.allocated.fetch_add(2, Ordering::Relaxed),
        usize::MAX - 1
    );
    assert_eq!(tracker.allocated(), 0);
    let incorrectly_admitted = tracker
        .acquire(2)
        .expect("wrap admits an impossible permit");
    // The old failing caller rolls back, leaving zero despite held permits.
    tracker.inner.allocated.fetch_sub(2, Ordering::Relaxed);
    assert_eq!(tracker.allocated(), 0);

    // Remove the modeled permit and restore the deliberately corrupted
    // counter so the real held permit can be dropped normally.
    incorrectly_admitted.forget();
    tracker
        .inner
        .allocated
        .store(usize::MAX - 1, Ordering::Relaxed);
    drop(held);
    assert!(tracker.is_quiescent());
    assert_eq!(tracker.active_byte_permit_tokens(), 0);
}

#[test]
fn overflow_rollback_counterfactual_publishes_a_false_token_count() {
    let tracker = ByteBudgetTracker::unlimited();
    tracker
        .inner
        .active_byte_permit_tokens
        .store(usize::MAX, Ordering::Relaxed);
    assert_eq!(
        tracker.acquire(0).expect_err("overflow").code(),
        Code::ResourceExhausted
    );
    assert_eq!(tracker.active_byte_permit_tokens(), usize::MAX);

    assert_eq!(
        tracker
            .inner
            .active_byte_permit_tokens
            .fetch_add(1, Ordering::Relaxed),
        usize::MAX
    );
    assert_eq!(tracker.active_byte_permit_tokens(), 0);
    let incorrectly_admitted = tracker.acquire(0).expect("wrap admits another token");
    tracker
        .inner
        .active_byte_permit_tokens
        .fetch_sub(1, Ordering::Relaxed);
    assert_eq!(tracker.active_byte_permit_tokens(), 0);

    // The synthetic original tokens are not real permits. Restore just
    // the modeled permit's charge before dropping it.
    tracker
        .inner
        .active_byte_permit_tokens
        .store(1, Ordering::Relaxed);
    drop(incorrectly_admitted);
    assert_eq!(tracker.active_byte_permit_tokens(), 0);
}

// Hold successful permits until both attempts complete, so exactly one
// increment can fit. This exercises overlapping public acquisitions rather
// than depending on scheduler timing to observe a transient wrap.
#[test]
fn concurrent_unlimited_byte_overflow_never_admits_two_permits() {
    use std::sync::{Arc, Barrier};

    let tracker = ByteBudgetTracker::unlimited();
    let original = tracker.acquire(usize::MAX - 1).expect("initial permit");
    let start = Arc::new(Barrier::new(3));
    let release = Arc::new(Barrier::new(3));
    let (tx, rx) = mpsc::channel();
    let mut workers = Vec::new();
    for _ in 0..2 {
        let tracker = tracker.clone();
        let start = Arc::clone(&start);
        let release = Arc::clone(&release);
        let tx = tx.clone();
        workers.push(thread::spawn(move || {
            start.wait();
            let permit = tracker.acquire(1);
            tx.send(permit.is_ok()).expect("report acquisition");
            release.wait();
            drop(permit);
        }));
    }
    start.wait();
    let first = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("first result");
    let second = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("second result");
    let allocated = tracker.allocated();
    release.wait();
    for worker in workers {
        worker.join().expect("worker completed");
    }
    assert_ne!(first, second, "exactly one increment fits");
    assert_eq!(allocated, usize::MAX);
    assert_eq!(tracker.allocated(), usize::MAX - 1);
    drop(original);
    assert!(tracker.is_quiescent());
}

#[test]
fn concurrent_token_overflow_never_admits_two_permits() {
    use std::sync::{Arc, Barrier};

    let tracker = ByteBudgetTracker::unlimited();
    // Simulate already-live permits without allocating usize::MAX objects.
    tracker
        .inner
        .active_byte_permit_tokens
        .store(usize::MAX - 1, Ordering::Relaxed);
    let start = Arc::new(Barrier::new(3));
    let release = Arc::new(Barrier::new(3));
    let (tx, rx) = mpsc::channel();
    let mut workers = Vec::new();
    for _ in 0..2 {
        let tracker = tracker.clone();
        let start = Arc::clone(&start);
        let release = Arc::clone(&release);
        let tx = tx.clone();
        workers.push(thread::spawn(move || {
            start.wait();
            let permit = tracker.acquire(0);
            tx.send(permit.is_ok()).expect("report acquisition");
            release.wait();
            drop(permit);
        }));
    }
    start.wait();
    let first = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("first result");
    let second = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("second result");
    let active = tracker.active_byte_permit_tokens();
    release.wait();
    for worker in workers {
        worker.join().expect("worker completed");
    }
    assert_ne!(first, second, "exactly one token fits");
    assert_eq!(active, usize::MAX);
    assert_eq!(tracker.active_byte_permit_tokens(), usize::MAX - 1);
    tracker
        .inner
        .active_byte_permit_tokens
        .store(0, Ordering::Relaxed);
}

#[test]
fn zero_byte_tokens_and_counter_overflow_are_independent_of_byte_budget() {
    let tracker = ByteBudgetTracker::with_limit(0);
    let empty = BytePermit::empty();
    assert_eq!(tracker.active_byte_permit_tokens(), 0);
    drop(empty);

    let mut zero = tracker.acquire(0).expect("zero-byte permit");
    assert_eq!(tracker.allocated(), 0);
    assert!(tracker.is_quiescent());
    assert_eq!(tracker.active_byte_permit_tokens(), 1);
    assert_eq!(tracker.peak_active_byte_permit_tokens(), 1);
    let second_zero = tracker.acquire(0).expect("another zero-byte permit");
    assert_eq!(tracker.active_byte_permit_tokens(), 2);
    zero.merge(second_zero);
    assert_eq!(tracker.active_byte_permit_tokens(), 1);
    assert_eq!(tracker.peak_active_byte_permit_tokens(), 2);
    assert_eq!(
        tracker.acquire(1).expect_err("byte limit").code(),
        Code::ResourceExhausted
    );
    assert_eq!(tracker.active_byte_permit_tokens(), 1);
    drop(zero);
    assert_eq!(tracker.active_byte_permit_tokens(), 0);

    let unlimited = ByteBudgetTracker::unlimited();
    unlimited
        .inner
        .active_byte_permit_tokens
        .store(usize::MAX, Ordering::SeqCst);
    for bytes in [0, 7] {
        let error = unlimited
            .acquire(bytes)
            .expect_err("token counter overflow must reject");
        assert_eq!(error.code(), Code::ResourceExhausted);
        assert!(
            error
                .message()
                .contains("byte permit token counter overflow")
        );
        assert_eq!(unlimited.allocated(), 0);
        assert_eq!(unlimited.peak_allocated(), 0);
        assert_eq!(unlimited.peak_active_byte_permit_tokens(), 0);
    }
    unlimited
        .inner
        .active_byte_permit_tokens
        .store(0, Ordering::SeqCst);
    let permit = unlimited.acquire(7).expect("rollback restored byte budget");
    drop(permit);
    assert_eq!(unlimited.allocated(), 0);
    assert_eq!(unlimited.active_byte_permit_tokens(), 0);
}

#[test]
fn byte_permit_merge_and_forget() {
    let tracker = ByteBudgetTracker::with_limit(200);
    let mut p1 = tracker.acquire(50).expect("p1");
    let p2 = tracker.acquire(60).expect("p2");
    assert_eq!(tracker.allocated(), 110);
    assert_eq!(tracker.active_byte_permit_tokens(), 2);

    p1.merge(p2);
    assert_eq!(p1.bytes(), 110);
    assert_eq!(tracker.allocated(), 110);
    assert_eq!(tracker.active_byte_permit_tokens(), 1);
    assert_eq!(tracker.peak_active_byte_permit_tokens(), 2);

    drop(p1);
    assert_eq!(tracker.allocated(), 0);
    assert_eq!(tracker.active_byte_permit_tokens(), 0);

    let p3 = tracker.acquire(30).expect("p3");
    p3.forget();
    assert_eq!(tracker.allocated(), 30);
    assert_eq!(tracker.active_byte_permit_tokens(), 0);
}

#[test]
fn merging_a_zero_byte_token_transfers_only_the_held_owners_token() {
    let first = ByteBudgetTracker::unlimited();
    let second = ByteBudgetTracker::unlimited();
    let mut zero = first.acquire(0).expect("first zero-byte token");
    let held = second.acquire(4).expect("second byte token");
    assert_eq!(first.active_byte_permit_tokens(), 1);
    assert_eq!(second.active_byte_permit_tokens(), 1);
    zero.merge(held);
    assert_eq!(first.active_byte_permit_tokens(), 0);
    assert_eq!(second.active_byte_permit_tokens(), 1);
    assert_eq!(second.allocated(), 4);
    drop(zero);
    assert_eq!(second.active_byte_permit_tokens(), 0);
    assert_eq!(second.allocated(), 0);
}

#[cfg(feature = "zstd")]
#[test]
fn zstd_window_is_separate_from_message_size_limits() {
    let limits = MessageLimits::new();
    assert_eq!(limits.max_zstd_window(), Some(8 * 1024 * 1024));
    assert_eq!(
        limits.with_unlimited_decoding().max_zstd_window(),
        Some(8 * 1024 * 1024)
    );
    let limits = limits.with_max_zstd_window(64 * 1024);
    assert_eq!(limits.max_zstd_window(), Some(64 * 1024));
    assert_eq!(limits.max_decoding(), Some(4 * 1024 * 1024));
    let lifted = limits.with_unlimited_decoding().with_unlimited_encoding();
    assert_eq!(lifted.max_decoding(), None);
    assert_eq!(lifted.max_encoding(), None);
    assert_eq!(lifted.max_zstd_window(), Some(64 * 1024));
    assert_eq!(
        lifted,
        MessageLimits::unlimited()
            .with_max_zstd_window(64 * 1024)
            .with_max_compression_frames(1024)
    );
    assert_eq!(MessageLimits::unlimited().max_zstd_window(), None);
}

#[test]
fn default_caps_inbound_only() {
    let limits = MessageLimits::default();
    assert!(limits.check_decode(4 * 1024 * 1024).is_ok());
    let err = limits
        .check_decode(4 * 1024 * 1024 + 1)
        .expect_err("over cap");
    assert_eq!(err.code(), Code::ResourceExhausted);
    assert!(limits.check_encode(usize::MAX).is_ok());
}

#[test]
fn unlimited_accepts_anything() {
    let limits = MessageLimits::unlimited();
    assert!(limits.check_decode(usize::MAX).is_ok());
    assert!(limits.check_encode(usize::MAX).is_ok());
}

#[test]
fn explicit_extremes_are_distinct_from_unlimited() {
    let none = MessageLimits::unlimited();
    for cap in [0, usize::MAX] {
        let limits = none
            .with_max_decoding(cap)
            .with_max_encoding(cap)
            .with_max_compression_frames(cap);
        assert_eq!(limits.max_decoding(), Some(cap));
        assert_eq!(limits.max_encoding(), Some(cap));
        assert_eq!(limits.max_compression_frames(), Some(cap));
        assert_eq!(limits.inflate_budget(), cap);
        assert_ne!(limits, none);
        assert!(limits.check_decode(cap).is_ok());
        assert!(limits.check_encode(cap).is_ok());
        assert_eq!(limits.check_decode(1).is_err(), cap == 0);
        assert_eq!(limits.check_encode(1).is_err(), cap == 0);
        assert_eq!(
            limits
                .with_unlimited_decoding()
                .with_unlimited_encoding()
                .with_unlimited_compression_frames(),
            none
        );
    }
    #[cfg(feature = "zstd")]
    assert_eq!(
        none.with_max_zstd_window(u64::MAX).max_zstd_window(),
        Some(u64::MAX)
    );
}

#[test]
fn builders_round_trip() {
    let limits = MessageLimits::new()
        .with_max_decoding(7)
        .with_max_encoding(9);
    assert_eq!(limits.max_decoding(), Some(7));
    assert_eq!(limits.max_encoding(), Some(9));
    let lifted = limits.with_unlimited_decoding().with_unlimited_encoding();
    assert_eq!(lifted.max_decoding(), None);
    assert_eq!(lifted.max_encoding(), None);
    assert!(lifted.check_decode(usize::MAX).is_ok());
    assert!(lifted.check_encode(usize::MAX).is_ok());
    let expected = MessageLimits::unlimited();
    let expected = expected.with_max_compression_frames(1024);
    #[cfg(feature = "zstd")]
    let expected = expected.with_max_zstd_window(8 * 1024 * 1024);
    assert_eq!(lifted, expected);
}

#[test]
fn compression_frame_count_is_independent_of_byte_limits() {
    let limits = MessageLimits::new();
    assert_eq!(limits.max_compression_frames(), Some(1024));
    let limits = limits
        .with_max_compression_frames(7)
        .with_unlimited_decoding()
        .with_unlimited_encoding();
    assert_eq!(limits.max_compression_frames(), Some(7));
    assert_eq!(limits.max_decoding(), None);
    assert_eq!(limits.max_encoding(), None);
    assert_eq!(
        limits
            .with_max_compression_frames(0)
            .max_compression_frames(),
        Some(0)
    );
    assert_eq!(
        limits
            .with_unlimited_compression_frames()
            .max_compression_frames(),
        None
    );
    assert_eq!(MessageLimits::unlimited().max_compression_frames(), None);
}
