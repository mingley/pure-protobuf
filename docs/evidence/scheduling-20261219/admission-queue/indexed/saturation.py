"""Follow all holders at the first rejected offer in separate instrumented runs."""
import argparse
from collections import Counter, defaultdict
import fcntl
import gzip
import json
import os
from pathlib import Path
import runpy

from compare import summarize
from load import CASES, PEERS, digest, fixed_peer, run_client

CASES = [c for c in CASES if c[0] in ("scheduled", "overload")]
HOLDERS = Path(__file__).resolve().parents[3] / "upload-20261219" / "holders.py"


def measure(args):
    lock = os.environ.get("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock")
    builds = [digest(path) for path in (args.before, args.indexed)]
    with gzip.open(args.reports, "xt") as stream:
        for block in range(3):
            order = PEERS[block:] + PEERS[:block]
            for case in CASES[::1 if block % 2 == 0 else -1]:
                with open(lock, "a") as guard:
                    fcntl.flock(guard, fcntl.LOCK_EX)
                    with fixed_peer(args, case[2]) as addr:
                        rows = [run_client(args, who, addr, case, trace=True) for who in order]
                for row in rows:
                    trace = row["metrics"]["offer_trace"]
                    row["metrics"]["offer_trace"] = {"first_overflow": trace.get("first_overflow")}
                data = dict(builds=builds, block=block, case=case, rows=rows)
                print(json.dumps(data, separators=(",", ":")), file=stream, flush=True)


def report(args):
    classify = runpy.run_path(str(HOLDERS))["classify"]
    groups = defaultdict(Counter)
    seen = set()
    identity = None
    with gzip.open(args.reports) as f:
        for line in f:
            record = json.loads(line)
            block, case = record["block"], tuple(record["case"])
            identity = identity or record["builds"]
            assert identity == record["builds"]
            assert 0 <= block < 3 and case in CASES and (block, case) not in seen
            seen.add((block, case))
            assert tuple(row["label"] for row in record["rows"]) == PEERS[block:] + PEERS[:block]
            for row in record["rows"]:
                stats = summarize(row, case[-1])
                assert stats["missed"] == stats["unfinished"] == stats["timeouts"] == 0
                group = groups[case[0], row["label"]]
                rejected = stats["overflow"]
                errors = row["metrics"]["status_errors"].copy()
                assert errors.pop("QUEUE_OVERFLOW", 0) == rejected == stats["unstarted"]
                assert sum(errors.values()) == stats["failed"]
                assert all(k.startswith("UNAVAILABLE:") and "too_many_data_frames" in k for k in errors)
                group.update(offers=stats["offered"], rejected=rejected, runs=int(bool(rejected)),
                             frame_errors=stats["failed"])
                holders = list(classify(row["metrics"], limit=case[1]))
                assert len(holders) == (case[1] if rejected else 0)
                group.update(h[-1] for h in holders)
    assert len(seen) == 3 * len(CASES)
    print("| Offers/s | Client | Offers | Rejected | DATA errors | Runs with rejections | Before start | Before reply | After reply | Finished | Overlap |")
    print("| ---: | --- |" + " ---: |" * 9)
    for name, _, _, rate in CASES:
        for who in PEERS:
            g = groups[name, who]
            print(f"| {rate:,} | {who} | {g['offers']:,} | {g['rejected']:,} | {g['frame_errors']} | {g['runs']}/3 | "
                  f"{g['waiting_to_start']} | {g['awaiting_first']} | {g['after_first']} | "
                  f"{g['finished']} | {g['overlap']} |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--indexed", type=Path)
    parser.add_argument("--server-cpus", default="0,1")
    parser.add_argument("--client-cpus", default="2,3")
    args = parser.parse_args()
    if args.before or args.indexed:
        assert args.before and args.indexed
        measure(args)
    report(args)
