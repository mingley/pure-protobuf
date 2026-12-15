"""Validate the archived outage schedule, attempts and client-visible outcomes offline."""
import gzip
import json
from pathlib import Path
from statistics import median
import sys

from load import (
    CLIENTS, COUNT, DEADLINE, EXPIRED, FAILURES, INTERVAL, OK, PROBES,
    REJECTED, UNAVAILABLE, WARM, capture, schedule,
)

ARCHIVE = Path(__file__).with_name("calls.json.gz")


def cases():
    modes = [(1, False), (2, False), (1, True), (2, True)]
    for shift in range(3):
        for count, pushback in (modes[::-1] if shift == 1 else modes):
            for name in CLIENTS[shift:] + CLIENTS[:shift]:
                yield name, count, pushback, False
    for name in CLIENTS:
        yield name, 1, True, True


def handlers(row):
    control = row["control"]
    seen = {i: [] for i in (*WARM, *range(COUNT))}
    activity = []
    for event in row["handlers"]:
        i, port, previous, begin, code, delay, end = event
        assert port in row["wire"] and 0 <= begin <= end
        assert i in WARM or begin < end
        attempt = len(seen[i])
        assert attempt < 3 and previous == (str(attempt) if attempt else None)
        if attempt:
            assert seen[i][-1][-1] <= begin
        failed = i < FAILURES or (i in PROBES and not attempt)
        assert code == (UNAVAILABLE if failed else OK)
        expected = 120 if control and i == 0 else 25
        assert delay == (expected if failed and row["pushback"] else None)
        seen[i].append(event)
        if i < COUNT:
            activity.extend([(begin, 1), (end, -1)])

    active = peak = 0
    for _, change in sorted(activity):
        active += change
        peak = max(peak, active)
    assert active == 0 and peak >= 2
    return seen, peak


def transport(row, seen):
    n, wire = row["channels"], row["wire"]
    assert len(wire) == n
    # Map warmup peer ports to channel indexes, including two warmups on one channel.
    assert all(len(seen[i]) == 1 for i in WARM)
    ports = [seen[i][0][1] for i in WARM]
    assert set(ports) == set(wire)
    assert all(event[1] == ports[i % n] for i in seen for event in seen[i])
    resets = 0
    for port, metrics in wire.items():
        messages = metrics["messages"]
        ids = [sid for sid, _, _ in messages] + metrics["resets"]
        assert len(set(ids)) == len(ids) and all(sid > 0 and sid % 2 for sid in ids)
        resets += len(metrics["resets"])
        events = [(e[0], e[4] == OK) for e in row["handlers"] if e[1] == port]
        assert sorted((i, success) for _, i, success in messages) == sorted(events)
        assert metrics["up"] >= 24 + 9 * (len(ids) + len(messages))
        assert metrics["down"] >= 9 * (len(messages) + sum(ok for _, ok in events))
    assert resets <= int(row["control"])
    return resets


def check(row):
    n, control = row["channels"], row["control"]
    plan, calls, wire = row["plan"], row["calls"], row["wire"]
    assert plan == schedule(control) and len(calls) == COUNT
    seen, peak = handlers(row)
    resets = transport(row, seen)
    lag, queue, elapsed = [], [], []
    dropped, rejected, unseen, late = [], [], [], []
    for i, (queued, dispatched, done, code) in enumerate(calls):
        due, budget, hold, _ = plan[i]
        assert due <= queued <= done
        if dispatched < 0:
            assert dispatched == -1 and code == EXPIRED and done >= due + budget and not seen[i]
            dropped.append(i)
            continue
        assert queued + hold <= dispatched < due + budget and dispatched <= done
        elapsed.append(done - due)
        lag.append(dispatched - due)
        queue.append(dispatched - queued)
        if dispatched >= due + INTERVAL:
            late.append(i)
        if code == REJECTED:
            assert not seen[i]
            rejected.append(i)
            continue
        if not seen[i]:
            unseen.append(i)
            continue
        if control and i == 0:
            assert len(seen[i]) == 1 and code == DEADLINE
            assert done >= due + budget and done < due + 120_000
        else:
            assert code == seen[i][-1][4]
        if i >= FAILURES:
            # Both early probes stop after one failure on separate channels.
            retries = i in PROBES and (n == 1 or i in PROBES[2:])
            assert len(seen[i]) == 1 + retries

    assert not unseen, f"dispatched calls with no handler: {unseen}"
    assert dropped == ([12] if control else [])
    assert rejected == ([20] if control else [])
    assert not control or 16 in late
    per_channel = [sum(len(seen[i]) for i in range(k, FAILURES, n)) for k in range(n)]
    assert per_channel == ([36] if control else [FAILURES // n + 7] * n), per_channel
    # Offers continue across the transition. Detect reordering independently on
    # each clock. A negative gap rules out a clean failure-then-credit sequence.
    handler_gap = min(e[-1] for i in range(FAILURES, COUNT) for e in seen[i]) - max(
        e[-1] for i in range(FAILURES) for e in seen[i])
    client_gap = min(c[2] for c in calls[FAILURES:] if c[3] == OK) - max(
        c[2] for c in calls[:FAILURES] if c[3] == UNAVAILABLE)
    overlap = min(handler_gap, client_gap) <= 0
    # Screen every launch against 10% of median observed completion time from its
    # scheduled start. Use even quick failures at face value to keep this conservative.
    lagged = max(lag) * 10 > median(elapsed)
    return dict(outage=sum(per_channel), probes=[len(seen[i]) for i in PROBES],
                streams=len(row["handlers"]) + resets, resets=resets, peak=peak,
                up=sum(w["up"] for w in wire.values()), down=sum(w["down"] for w in wire.values()),
                max_lag=max(lag), max_queue=max(queue), late=late, dropped=dropped,
                rejected=rejected, unseen=unseen, lagged=lagged,
                deadlines=sum(call[3] == DEADLINE for call in calls),
                handler_gap=handler_gap, client_gap=client_gap, overlap=overlap,
                eligible=not (lagged or late or dropped or rejected or unseen or overlap))


def report(rows):
    groups = {}
    for key, row in zip(cases(), rows, strict=True):
        assert key == tuple(row[k] for k in ("client", "channels", "pushback", "control"))
        values = check(row)
        if row["control"]:
            assert not values["eligible"]
        groups.setdefault(key, []).append(values)
    print("client    ch delay    outage probes  streams up/down bytes peak max lag/queue µs"
          " late drop deadline reject unseen reset lagged overlap")
    eligible = True
    for (name, n, push, control), runs in groups.items():
        if not control:
            eligible &= all(r["eligible"] for r in runs)
        delay = "control" if control else "push" if push else "backoff"
        up, down = [median(r[k] for r in runs) for k in ("up", "down")]
        peak, lag, queue = [max(r[k] for r in runs) for k in ("peak", "max_lag", "max_queue")]
        late, drop, reject, unseen = [sum(len(r[k]) for r in runs)
                                      for k in ("late", "dropped", "rejected", "unseen")]
        deadlines = sum(r["deadlines"] for r in runs)
        resets = sum(r["resets"] for r in runs)
        lagged = sum(r["lagged"] for r in runs)
        overlap = sum(r["overlap"] for r in runs)
        probes = "/".join(map(str, runs[0]["probes"]))
        print(f"{name:9} {n:2} {delay:7} {runs[0]['outage']:6} {probes} {runs[0]['streams']:7}"
              f" {up:5}/{down:<5} {peak:4} {lag:7}/{queue:<7} {late:4} {drop:4}"
              f" {deadlines:8} {reject:6} {unseen:6} {resets:5} {lagged:6} {overlap:7}")
    print("All main offers passed the launch checks." if eligible
          else "Main cases failed the timing checks. Reject a matched-rate comparison.")


def replay(path=ARCHIVE):
    return json.loads(gzip.decompress(path.read_bytes()))


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("enable Python assertions")
    if len(sys.argv) == 5 and sys.argv[1] == "--capture":
        clients = dict(zip(CLIENTS, [sys.argv[2], sys.argv[3], None], strict=True))
        data = [capture(name, clients[name], count, push, control)
                for name, count, push, control in cases()]
        with Path(sys.argv[4]).open("xb") as out:
            out.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))
        report(data)
    elif len(sys.argv) <= 2:
        report(replay(Path(sys.argv[1])) if len(sys.argv) == 2 else replay())
    else:
        raise SystemExit("usage: report.py [--capture NATIVE GO_CLIENT OUTPUT.gz | INPUT.gz]")
