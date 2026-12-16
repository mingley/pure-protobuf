"""Time service polls through header submission on a single streaming connection."""
import argparse
import gzip
import json
from math import ceil
import os
from pathlib import Path
from runpy import run_path
from statistics import mean, median
from struct import Struct
from typing import NamedTuple

HERE = Path(__file__).resolve().parent
PIN = run_path(str(HERE / "prepare.py"))["PIN"]
STAGES = run_path(str(HERE.parent / "rx-10h/stages.py"))
require = STAGES["require"]
ENTRY = Struct("<14Q")


class Call(NamedTuple):
    # First ten columns match RX-10h. All intervals are ns.
    receive: int
    waiting: int
    admit: int
    schedule: int
    respond: int
    queue: int
    write: int
    first: int
    wire: int
    data: int
    polls: int
    active: int
    cpu: int
    # Monotonic wall offsets relative to first service poll.
    handler: int
    spawn: int
    returned: int
    producer: int

    @property
    def observed(self):
        return self.data <= self.receive + self.waiting + self.admit + self.schedule

    @property
    def gap(self):
        return self.respond - self.active

    def validate(self):
        require(all(type(x) is int and x >= 0 for x in self), "invalid interval")
        require(self.polls > 0 and 0 < self.active <= self.respond, "poll accounting")
        require(self.polls > 1 or self.gap == 0, "gap in a single poll")
        # The handler doesn't yield while validating and spawning. The task
        # it spawns may run on a different worker even before spawn returns.
        require(self.handler <= self.spawn <= self.returned <= self.respond, "handler order")
        require(self.returned - self.handler <= self.active, "handler outside polls")
        require(self.spawn <= self.producer <= self.respond + self.queue + self.write + self.first,
                "producer outside reply")


def decode(trace, marks, count):
    rows = list(ENTRY.iter_unpack(marks))
    stages = STAGES["intervals"](trace, (r[:7] for r in rows), count)
    return [Call(*s, *r[7:10], *(t - r[4] for t in r[10:]))
            for s, r in zip(stages, rows, strict=True)]


def check(row, job, count):
    calls = row["spans"]
    STAGES["check"](dict(row, spans=[c[:10] for c in calls]), job, count)
    for c in calls:
        require(len(c) == len(Call._fields), "wrong poll record size")
        Call(*c).validate()


def tail(calls):
    # Select by one duration before looking at any component of the delay.
    return sorted(calls, key=lambda c: c.respond)[-ceil(len(calls) / 100):]


def describe(groups):
    slow = [tail(g) for g in groups]
    flat = [c for g in groups for c in g]
    slowest = [c for g in slow for c in g]
    print("  calls", len(flat), "multiple polls", sum(c.polls > 1 for c in flat),
          "producer after headers", sum(c.producer > c.respond for c in flat),
          "CPU above wall", sum(c.cpu > c.active for c in flat))
    multi = [c for c in flat if c.polls > 1]
    if multi:
        print("  multiple polls with DATA by dequeue", sum(c.data <= c.receive + c.waiting for c in multi),
              "exactly two polls", sum(c.polls == 2 for c in multi),
              "handler later than total in-poll time", sum(c.handler > c.active for c in multi),
              "median gap", median(c.gap for c in multi) / 1000)
    print("  slowest 1%", len(slowest), "multiple polls", sum(c.polls > 1 for c in slowest),
          "final DATA after poll entry", sum(not c.observed for c in slowest))
    for name, value in [
        ("pending accept", lambda c: c.waiting),
        ("dequeue to headers", lambda c: c.admit + c.schedule + c.respond),
        ("poll to headers", lambda c: c.respond),
        ("inside polls", lambda c: c.active),
        ("thread CPU", lambda c: c.cpu),
        ("between polls", lambda c: c.gap),
        ("poll to handler", lambda c: c.handler),
        ("prepare", lambda c: c.spawn - c.handler),
        ("spawn", lambda c: c.returned - c.spawn),
        ("return to headers", lambda c: c.respond - c.returned),
        ("producer start", lambda c: c.producer - c.spawn),
    ]:
        ps = [STAGES["p99"]([value(c) for c in g]) for g in groups]
        means = [mean(map(value, g)) / 1000 for g in slow]
        print(f"  {name:19} p99 {median(ps):7.2f}", [round(t, 2) for t in ps],
              "slow means", [round(t, 2) for t in means],
              f"pooled {mean(map(value, slowest)) / 1000:.2f}")


def report(path):
    data = json.loads(gzip.decompress(path.read_bytes()))
    n = data["count"]
    require(n in (128, 4096) and data["source"] == PIN and data["stock"] != data["traced"], "capture")
    jobs = STAGES["F"]["jobs"](n == 128)
    rows = {}
    for row, job in zip(data["rows"], jobs, strict=True):
        check(row, job, n)
        rows[job] = row
    print(PIN, len(rows) * n, "successful calls on CPUs", data["cpus"],
          data["end"]["nr_throttled"] - data["start"]["nr_throttled"], "throttles")
    for depth in (8, 1):
        for peer in ("native", "tonic"):
            print(depth, peer, "microseconds")
            blocks = range(1 if n == 128 else 4)
            for traced in (False, True):
                arm = [rows[b, depth, peer, traced] for b in blocks]
                client = [r["metrics"]["first_response_latency_nanos"]["p99_nanos"] / 1000 for r in arm]
                print("traced" if traced else "stock", "client p99", round(median(client), 2),
                      [round(t, 2) for t in client])
            calls = [[Call(*c) for c in r["spans"]] for r in arm]
            print("all streams")
            describe(calls)
            observed = [[c for c in g if c.observed] for g in calls]
            print("final request DATA observed by first poll")
            if all(observed):
                describe(observed)
            else:
                print("  missing sample in at least one block")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data", type=Path, default=HERE / "polls.json.gz")
    parser.add_argument("--capture", type=Path, nargs=2, metavar=("STOCK", "TRACED"))
    parser.add_argument("--pilot", action="store_true")
    args = parser.parse_args()
    if args.capture:
        require(not os.environ.get("LD_PRELOAD"), "unexpected preload")
        STAGES["capture"](*(p.resolve() for p in args.capture), args.data, args.pilot,
                          pin=PIN, decode=decode, check_row=check)
    report(args.data)
