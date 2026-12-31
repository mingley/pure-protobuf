//! CPU time a call may use on the task that drives its connection.
//!
//! Handing a message to another task costs a thread wakeup, which is more
//! than most handlers and uploads do with the message. Work that uses more
//! than this budget moves to its own task and leaves the connection free.

use std::time::Duration;

/// Unit tests run unoptimized and share the CPUs, so their polls take longer.
const SCALE: u64 = if cfg!(test) { 20 } else { 1 };

/// A handoff costs about a tenth of this.
pub(crate) const LOCAL_BUDGET: Duration = Duration::from_micros(100 * SCALE);

/// What each poll earns back while the call has the connection to itself.
const REFILL: Duration = Duration::from_micros(10 * SCALE);

pub(crate) struct LocalBudget(Duration);

impl LocalBudget {
    pub(crate) fn new() -> Self {
        Self(LOCAL_BUDGET)
    }

    /// Charge one poll. False once the budget is gone.
    ///
    /// A call that is `alone` delays no other call, so it stays for as long
    /// as its polls average less than [`REFILL`]. One slow poll does not move
    /// it: the time is wall time, so the thread may have been preempted.
    pub(crate) fn spend(&mut self, mut used: Duration, alone: bool) -> bool {
        if alone {
            self.0 = (self.0 + REFILL).min(LOCAL_BUDGET);
            used = used.min(LOCAL_BUDGET / 2);
        }
        self.0 = self.0.saturating_sub(used);
        !self.0.is_zero()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_polls_last_only_while_the_call_is_alone() {
        let polls = |alone| {
            let mut budget = LocalBudget::new();
            (0..1000)
                .take_while(|_| budget.spend(REFILL / 2, alone))
                .count()
        };
        assert_eq!(polls(true), 1000);
        assert_eq!(polls(false), 19);
    }

    #[test]
    fn long_polls_exhaust_the_budget_of_a_lone_call() {
        let mut budget = LocalBudget::new();
        assert!(budget.spend(Duration::from_secs(1), true));
        assert!(budget.spend(Duration::from_secs(1), true));
        assert!(!budget.spend(Duration::from_secs(1), true));
        assert!(!LocalBudget::new().spend(LOCAL_BUDGET, false));
    }
}
