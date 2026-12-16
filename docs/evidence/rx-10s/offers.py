"""Replay the constant-rate admission observer in rpc-bench/src/load/offers.rs."""


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def natural(x):
    return type(x) is int and x >= 0


def pick(values, percent):
    # rpc-bench/src/report.rs rounds nonnegative ranks to nearest, ties up.
    return sorted(values)[((len(values) - 1) * percent + 50) // 100]


def check(m, n, rate):
    """Validate all events. Any rejection still disqualifies a performance pair."""
    trace = m["offer_trace"]
    rows = trace["offers"]
    cap, duration = trace["max_in_flight"], m["duration_nanos"]
    require(natural(n) and n > 0 and natural(rate) and rate > 0 and 10**9 % rate == 0,
            "expected whole-nanosecond constant spacing")
    require(cap == 8 and natural(duration) and n == len(rows) == trace["limit"] == m["offered_rpcs"]
            and trace["omitted"] == 0 and m.get("first_unoffered_ns") is None, "trace coverage")
    due_lag, start_lag, low, high, service, e2e = [], [], [], [], [], []
    prior = []
    previous = peak = rejected = pending = 0
    for i, r in enumerate(rows):
        due, now, free = r["scheduled_ns"], r["offered_ns"], r["permits_before"]
        start, finish = r["task_start_ns"], r["task_finish_ns"]
        require(all(map(natural, (due, now, free))) and due == i * (10**9 // rate)
                and max(previous, due) <= now <= duration and free <= cap, "offer clock or permits")
        previous = now
        due_lag.append(now - due)
        # A finish timestamp precedes releasing the permit. The snapshot of
        # available capacity follows now. Either side can race a completion.
        prior = [(s, f) for s, f in prior if f > now]
        peak = max(peak, len(prior))
        until = rows[i+1]["offered_ns"] if i+1 < n else duration
        require(peak <= cap and cap - len(service) <= free <= cap - sum(f > until for _, f in prior),
                "impossible outstanding count")
        if r["admitted"] is True:
            require(natural(start) and natural(finish) and now <= start <= finish <= duration
                    and r["outcome"] == "success" and sum(f > until for _, f in prior) < cap,
                    "task clock or result")
            prior.append((start, finish))
            start_lag.append(start-now)
            low.append(start-due)
            high.append(start-due)
            service.append(finish-start)
            e2e.append(finish-due)
        else:
            require(r["admitted"] is False and free == 0 and start is finish is None
                    and r["outcome"] == "rejected", "rejected task")
            rejected += 1
            pending += any(s > now for s, _ in prior)
            # The rejection branch records lag after the pre-check sample
            # and before the scheduler observes the next offer.
            low.append(now-due)
            high.append(until-due)
    require(0 < len(service) == m["successful_rpcs"] == m["attempted_rpcs"]
            == m["dispatched_rpcs"] == m["completed_rpcs"] == m["first_response_samples"]
            and m["unstarted_rpcs"] == m["queue_overflows"] == rejected
            and m["failed_rpcs"] == m["timeouts"] == m["unfinished_rpcs"] == 0
            and m["status_errors"] == ({"QUEUE_OVERFLOW": rejected} if rejected else {}),
            "admission accounting")
    for key, percent in (("p50", 50), ("p99", 99), ("max", 100)):
        lag = m["scheduling_lag_nanos"][key]
        require(natural(lag) and pick(low, percent) <= lag <= pick(high, percent), "lag quantile")
        for label, values in (("service_latency_nanos", service), ("e2e_latency_nanos", e2e)):
            require(m[label][key + "_nanos"] == pick(values, percent), label)
    return dict(offer_p99=pick(due_lag, 99), start_p99=pick(start_lag, 99),
                peak_outstanding=peak, rejected=rejected, pending_rejects=pending)
