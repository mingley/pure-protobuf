"""Replay RX-10r from the repository root. Saved failures must remain failures."""
from collections import Counter
import gzip
from hashlib import sha256
import json
from pathlib import Path

import screen
from screen import require


HERE = Path(__file__).resolve().parent


def hashes(path):
    return {name: digest for digest, name in (line.split() for line in path.read_text().splitlines())}


def header(doc, mode):
    require(doc["mode"] == mode and doc["workers"] == 2 and doc["cpus"] == list(range(4))
            and doc["server"] == screen.SERVER and doc["client"] == screen.CLIENT
            and doc["hashes"] == hashes(HERE / "binaries.sha256"), "different build or mode")


def failed(name, launches, rejected):
    with gzip.open(HERE / name, "rt") as data:
        header(json.loads(next(data)), "fixed")
        rows = list(map(json.loads, data))
    jobs = list(screen.schedule())[:launches]
    require(len(rows) == len(jobs), "wrong number of launches")
    for row, job in zip(rows[:-1], jobs[:-1], strict=True):
        screen.check(row, job, "fixed")
    row, job = rows[-1], jobs[-1]
    try:
        screen.check(row, job, "fixed")
    except ValueError as exc:
        # The same launch order, commands, server settings and payload
        # validation apply up through the rejecting client's exit status.
        require(str(exc) == "unsuccessful client", "unexpected failure")
    else:
        raise ValueError("accepted a failed arm")
    m = row["metrics"]
    n, _, _ = screen.commands(job, "fixed")
    require(row["client_exit"] == 1 and n == m["offered_rpcs"] == 512
            and m["unstarted_rpcs"] == m["queue_overflows"] == rejected
            and m["status_errors"] == {"QUEUE_OVERFLOW": rejected}
            and m["failed_rpcs"] == m["timeouts"] == m["unfinished_rpcs"] == 0
            and m["dispatched_rpcs"] == m["attempted_rpcs"] == m["completed_rpcs"]
            == m["successful_rpcs"] == m["first_response_samples"] == n - rejected,
            "wrong rejection accounting")
    print(name, "stopped at launch", len(rows), job, "successes", n-rejected,
          "of", n, "rejected", rejected, "excluded from comparisons")


def summary(name, successes):
    cfg, _, count, throttles = screen.load(HERE / name)
    header(cfg, name.removesuffix(".gz"))
    require(count == successes and throttles == 0, "unexpected population or throttling")
    screen.report(HERE / name)


def first_frames():
    single, population = Counter(), Counter()
    with gzip.open(HERE / "writes.gz", "rt") as data:
        next(data)
        for job in screen.schedule():
            row = json.loads(next(data))
            _, depth, gap, arm = job
            if (depth, gap) != (1, 0):
                continue
            first = {}
            for sid, size, kind, _ in row["wire"]["frames"]:
                if kind == 0 and size:
                    first.setdefault(sid, size)
            population[arm] += len(first)
            single[arm] += sum(n == screen.pair.MESSAGE for n in first.values())
    for arm in screen.ARMS:
        require(population[arm] == 512, "missing first DATA frame")
        print(arm, "first DATA held one whole reply", single[arm], "of", population[arm])


if __name__ == "__main__":
    for name, digest in hashes(HERE / "SHA256SUMS").items():
        require(sha256((HERE / name).read_bytes()).hexdigest() == digest, "changed " + name)
    summary("closed.gz", 67584)
    summary("writes.gz", 5120)
    first_frames()
    failed("fixed.gz", 1, 1)
    failed("repeat-fixed.gz", 26, 8)
