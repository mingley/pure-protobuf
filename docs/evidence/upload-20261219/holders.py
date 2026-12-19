"""Check every first-overflow cohort against its run and retain raw timestamps."""
import argparse
import csv
import json
from pathlib import Path

EVENTS = ["scheduled_ns", "offered_ns", "admitted_ns", "task_start_ns", "first_reply_ns",
          "task_finish_ns", "permit_released_ns"]


def check(path, rejected, limit=128):
    m = json.loads(path.read_text())
    if m["queue_overflows"] != rejected or m["status_errors"] != ({"QUEUE_OVERFLOW": rejected} if rejected else {}):
        raise ValueError(f"{path} rejection counts disagree")
    yield from classify(m, limit)


def classify(m, limit):
    """Classify each holder after the caller has validated all failure counts."""
    trace = m["offer_trace"]
    failed = trace.get("first_overflow")
    if bool(failed) != bool(m["queue_overflows"]):
        raise ValueError(f"{path} rejection count disagrees with trace")
    if m.get("first_response_samples") != m["completed_rpcs"]:
        raise ValueError(f"{path} missing first response samples")
    if not failed:
        return
    missed = failed["offer_index"]
    start, end = failed["offered_ns"], failed["checked_ns"]
    holders = failed["holders"]
    indices = {h["offer_index"] for h in holders}
    if not (len(holders) == len(indices) == limit and 0 <= min(indices)
            and max(indices) < missed < m["offered_rpcs"]
            and failed["scheduled_ns"] <= start <= end):
        raise ValueError(f"{path} inconsistent saturation snapshot")
    for h in sorted(holders, key=lambda x: x["offer_index"]):
        times = [h[k] for k in EVENTS]
        if (any(type(t) is not int or t < 0 for t in times) or times != sorted(times)
                or h["admitted_ns"] > start or h["permit_released_ns"] < start):
            raise ValueError(f"{path} inconsistent holder milestones {h}")
        # The failed check lies between two clock reads. Classify a
        # milestone inside that interval conservatively, including ties.
        if any(start <= t <= end for t in times[3:]):
            stage = "overlap"
        elif h["task_start_ns"] > end:
            stage = "waiting_to_start"
        elif h["first_reply_ns"] > end:
            stage = "awaiting_first"
        elif h["task_finish_ns"] > end:
            stage = "after_first"
        else:
            stage = "finished"
        yield [missed, failed["scheduled_ns"], start, end, h["offer_index"], *times, stage]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    root = parser.parse_args().directory
    with (root / "admission.csv").open() as f, (root / "holders.csv").open("x", newline="") as g:
        out = csv.writer(g, lineterminator="\n")
        keys = ["block", "client", "server", "gap_ms"]
        out.writerow([*keys, "miss_index", "miss_scheduled_ns", "miss_offered_ns",
                      "miss_checked_ns", "offer_index", *EVENTS, "stage"])
        for run in csv.DictReader(f):
            if run["client"] == "control":
                continue
            label = [run[k] for k in keys]
            for row in check(root / "-".join(label) / "metrics.json", int(run["rejected"])):
                out.writerow([*label, *row])


if __name__ == "__main__":
    main()
