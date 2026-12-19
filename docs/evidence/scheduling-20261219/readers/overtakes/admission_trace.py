"""Summarize one isolated admission diagnostic. No comparisons or timing scores."""
import argparse
import csv
import gzip
import io
import json
import random
from bisect import bisect_right
from collections import Counter, defaultdict, namedtuple
from pathlib import Path

Row = namedtuple("Row", "conn call scheduled_ns actual_ns start start_ns check check_ns "
                 "blocked repolls rechecks registrations commit commit_ns stream first_ns")
Order = namedtuple("Order", "start_rank check_rank commit_rank during_check_to_commit "
                   "later_start later_check post_check_start")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def read(file):
    records = csv.reader(file)
    require(next(records, None) == list(Row._fields), "wrong header")
    rows = []
    for fields in records:
        if fields[:1] == ["#end"]:
            _, started, calls, status = fields
            require(status == "complete", "partial completion footer")
            require(next(records, None) is None, "data after footer")
            require(len(rows) == int(started) <= 300_000, "overflow or truncated trace")
            return rows, int(calls)
        require(len(rows) < 300_000, "trace exceeded row limit")
        rows.append(Row(*map(int, fields)))
    raise ValueError("missing completion footer")


class Seen:
    """Fenwick tree over event positions of previously committed attempts."""
    def __init__(self, positions):
        self.positions = sorted(positions)
        self.tree = [0] * (len(self.positions) + 1)

    def add(self, event):
        i = bisect_right(self.positions, event)
        while i < len(self.tree):
            self.tree[i] += 1
            i += i & -i

    def through(self, event):
        total = 0
        i = bisect_right(self.positions, event)
        while i:
            total += self.tree[i]
            i -= i & -i
        return total


def ordering(rows):
    # Include immediate admissions and all retries. A censored attempt may
    # have arrived earlier but cannot overtake a successful commitment.
    by_connection = defaultdict(list)
    for r in rows:
        by_connection[r.conn].append(r)
    for group in by_connection.values():
        starts = Seen(r.start for r in group)
        checks = Seen(r.check for r in group if r.check)
        done = sorted((r for r in group if r.commit), key=lambda r: r.commit)
        commits = [r.commit for r in done]
        previous = 0
        for i, r in enumerate(done):
            require(previous < r.stream <= 0x7fffffff and r.stream % 2, "client ID order")
            previous = r.stream
            yield r, Order(
                bisect_right(starts.positions, r.start),
                bisect_right(checks.positions, r.check),
                i + 1,
                i - bisect_right(commits, r.check),
                i - starts.through(r.start),
                i - checks.through(r.check),
                i - starts.through(r.check),
            )
            starts.add(r.start)
            checks.add(r.check)


def quantiles(values):
    data = sorted(values)
    if not data:
        return None
    # Same nearest-rank rounding as rpc-bench/src/report.rs.
    return {f"p{p}": data[int((len(data) - 1) * (p / 100) + 0.5)]
            for p in [50, 95, 99]} | {"max": data[-1], "sum": sum(data)}


def paired(pairs):
    if not pairs:
        return {"count": 0}
    return {
        "count": len(pairs),
        "blocked": sum(r.blocked for r, _ in pairs),
        "scheduled_to_actual_ns": quantiles(r.actual_ns - r.scheduled_ns for r, _ in pairs),
        "actual_to_h2_start_ns": quantiles(r.start_ns - r.actual_ns for r, _ in pairs),
        "start_to_check_ns": quantiles(r.check_ns - r.start_ns for r, _ in pairs),
        "check_to_commit_ns": quantiles(r.commit_ns - r.check_ns for r, _ in pairs),
        "commit_to_first_ns": quantiles(r.scheduled_ns + r.first_ns - r.commit_ns
                                        for r, _ in pairs),
        "first_ns": quantiles(r.first_ns for r, _ in pairs),
        "later_check": quantiles(order.later_check for _, order in pairs),
    }


def summarize(rows, calls, metrics=None, details=None):
    events = set()
    identities = {}
    for r in rows:
        require(0 <= r.call <= calls and r.conn > 0 and r.start > 0, "invalid identity")
        require(min(r[:-1]) >= 0 and r.first_ns >= -1 and r.blocked in (0, 1), "invalid value")
        require(r.scheduled_ns <= r.actual_ns <= r.start_ns, "invalid worker start")
        if r.call:
            timing = r.scheduled_ns, r.actual_ns
            require(identities.setdefault(r.call, timing) == timing, "retry changed call timing")
        if r.check:
            require(r.start < r.check and r.start_ns <= r.check_ns, "invalid capacity check")
        else:
            require(not (r.blocked or r.commit or r.check_ns), "missing check")
        if r.commit:
            require(r.check < r.commit and r.check_ns <= r.commit_ns, "invalid commit")
        else:
            require(not (r.stream or r.commit_ns), "missing commit")
        for event in (r.start, r.check, r.commit):
            if event:
                require(event not in events, "duplicate event")
                events.add(event)
    require(max(events, default=0) == len(events), "missing event")
    require(rows, "no native admissions recorded")
    attempts = Counter(r.call for r in rows if r.call)
    committed = list(ordering(rows))
    if details:
        writer = csv.writer(details, lineterminator="\n")
        writer.writerow(Row._fields + Order._fields)
        writer.writerows(r + order for r, order in committed)
    blocked = [(r, order) for r, order in committed if r.blocked]
    single = [(r, order) for r, order in committed if r.first_ns >= 0 and attempts[r.call] == 1]
    require(all(r.scheduled_ns + r.first_ns >= r.commit_ns for r, _ in single), "reply before ID")
    replies = quantiles(r.first_ns for r in rows if r.first_ns >= 0)
    tail = [(r, order) for r, order in single if r.first_ns >= replies["p99"]]
    result = {
        "connections": len({r.conn for r in rows}),
        "calls_started": calls,
        "calls_without_scoped_attempt": calls - len(attempts),
        "multi_attempt_calls": sum(n > 1 for n in attempts.values()),
        "unscoped_attempts": sum(not r.call for r in rows),
        "attempts": len(rows),
        "before_check_only": sum(not r.check for r in rows),
        "without_commit": len(rows) - len(committed),
        "committed": len(committed),
        "blocked_without_commit": sum(r.blocked and not r.commit for r in rows),
        "blocked_committed": len(blocked),
        "blocked_overtaken": sum(order.later_check > 0 for _, order in blocked),
        "blocked_check_to_commit_ns": quantiles(r.commit_ns - r.check_ns for r, _ in blocked),
        "blocked_counts": {
            field: quantiles(getattr(o, field) for _, o in blocked) for field in Order._fields[3:]
        } | {field: quantiles(getattr(r, field) for r, _ in blocked)
             for field in ("repolls", "rechecks", "registrations")},
        "committed_without_first": sum(r.first_ns < 0 for r, _ in committed),
        "recorded_first": sum(r.first_ns >= 0 for r in rows),
        "recorded_first_ns": replies,
        "single_attempt_with_first": paired(single),
        "single_attempt_at_or_above_first_p99": paired(tail),
    }
    if metrics is not None:
        # Queue overflows never enter dispatched. At drain, a dispatched
        # task can be aborted before its first poll and counts as unfinished.
        before_poll = metrics["dispatched_rpcs"] - calls
        require(0 <= before_poll <= metrics["unfinished_rpcs"],
                "call count disagrees with load report")
        result["dispatched_without_start"] = before_poll
        require(result["recorded_first"] == metrics.get("first_response_samples", 0),
                "first-reply count disagrees with load report")
        if replies:
            for key in ("p50", "p95", "p99", "max"):
                require(replies[key] == metrics["first_response_latency_nanos"][key + "_nanos"],
                        f"first-reply {key} disagrees with load report")
        result["load"] = {key: metrics.get(key) for key in (
            "offered_rpcs", "dispatched_rpcs", "successful_rpcs", "failed_rpcs", "timeouts",
            "unfinished_rpcs", "unstarted_rpcs", "queue_overflows", "first_unoffered_ns",
            "status_errors")}
    return result


def self_test():
    rng = random.Random(710)
    for size in range(1, 25):
        for _ in range(24):
            # Random valid interleavings, including tied clocks, IDs reused
            # across connections, cancellations and immediate admissions.
            steps = [i for i in range(size) for _ in range(rng.choice((1, 2, 3, 3, 3)))]
            rng.shuffle(steps)
            events = [[] for _ in range(size)]
            for order, i in enumerate(steps, 1):
                events[i].append(order)
            rows = []
            for i, seq in enumerate(events):
                start, check, commit = (seq + [0, 0])[:3]
                rows.append(Row(rng.randint(1, 3), i + 1, 0, 0, start, 0, check, 0,
                                int(bool(check) and rng.choice((True, False))), 0, 0, 0,
                                commit, 0, 2 * commit + 1 if commit else 0, -1))
            rng.shuffle(rows)
            for r, order in ordering(rows):
                group = [s for s in rows if s.conn == r.conn]
                prior = [s for s in group if 0 < s.commit < r.commit]
                expected = Order(sum(s.start <= r.start for s in group),
                                 sum(0 < s.check <= r.check for s in group), len(prior) + 1,
                                 sum(s.commit > r.check for s in prior),
                                 sum(s.start > r.start for s in prior),
                                 sum(s.check > r.check for s in prior),
                                 sum(s.start > r.check for s in prior))
                require(order == expected, (r, order, expected))
    header = ",".join(Row._fields) + "\n"
    sample = header + (
        "1,1,0,1,1,2,2,3,1,3,2,2,8,12,3,20\n"
        "1,2,1,2,3,4,4,5,0,0,0,0,5,6,1,9\n"
        "1,3,2,3,6,7,7,8,1,0,1,1,0,0,0,-1\n"
        "2,3,2,3,9,9,10,10,0,0,0,0,11,12,1,15\n")
    metrics = {"offered_rpcs": 4, "dispatched_rpcs": 3, "unstarted_rpcs": 1, "unfinished_rpcs": 0,
               "first_response_samples": 3,
               "first_response_latency_nanos": {"p50_nanos": 15, "p95_nanos": 20, "p99_nanos": 20,
                                                "max_nanos": 20}}
    details = io.StringIO()
    rows, calls = read(io.StringIO(sample + "#end,4,3,complete\n"))
    summary = summarize(rows, calls, metrics, details)
    require(len(details.getvalue().splitlines()) == 4, "missing commit details")
    require(summary["single_attempt_at_or_above_first_p99"]["check_to_commit_ns"]["sum"] == 9,
            "reply attribution")
    require(summary["blocked_counts"]["later_check"]["max"] == 1, "ordinal inversion")
    require(summary["multi_attempt_calls"] == summary["blocked_without_commit"] == 1, "retry")
    require(summary["single_attempt_with_first"]["count"] == 2, "retry pairing")
    for text in [sample, sample + "#end,5,3,complete\n", sample + "#end,4,3,complet",
                 sample + "#end,4,3,complete\ntrailing\n"]:
        try:
            read(io.StringIO(text))
        except ValueError:
            continue
        raise ValueError("accepted partial output")
    print("576 brute-force comparisons and retry, censoring, load metrics, footer checks passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path, nargs="?")
    parser.add_argument("--metrics", type=Path, help="rpc-bench load JSON from the same process")
    parser.add_argument("--details", type=Path, help="write per-connection ranks for all commits")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if not args.trace:
        parser.error("provide trace.csv[.gz] or --self-test")
    with (gzip.open if args.trace.suffix == ".gz" else open)(args.trace, "rt") as file:
        rows, calls = read(file)
    metrics = json.loads(args.metrics.read_text()) if args.metrics else None
    if args.details:
        with args.details.open("x") as details:
            result = summarize(rows, calls, metrics, details)
    else:
        result = summarize(rows, calls, metrics)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
