"""Validate paired output from run.py and summarize client costs per exchange."""
import argparse
import collections
import json
import re
from pathlib import Path
from statistics import median

from run import DEPTH, METRICS, check, validate


def replay(rows, *, mode=None, n=None, rep=None, warm=None, width=None, op=None):
    check(len(rows) > 0 and len(rows) % 2 == 0, "missing client leg")
    groups = collections.defaultdict(list)
    ref = rows[0]
    for key, target in (("mode", mode), ("exchanges", n), ("warmup", warm)):
        if target is not None:
            check(ref[key] == target, f"unexpected {key}")
    # The report alone cannot detect truncation at a whole block boundary.
    if rep is not None:
        plan = [(i, w, method) for i in range(rep)
                for w in (width or [52]) for method in (op or DEPTH)]
        observed = [(row["rep"], row["name_bytes"], row["op"]) for row in rows[::2]]
        check(observed == plan, "incomplete or reordered capture schedule")
    else:
        check(width is None and op is None, "specify --rep with --width or --op")
    check(set(ref["sha256"]) == {"base", "wait", "peer"}, "missing sha256")
    check(all(re.fullmatch("[a-f0-9]{64}", v) for v in ref["sha256"].values()), "bad digest")
    check(ref["sha256"]["base"] != ref["sha256"]["wait"], "identical clients")
    for left, right in zip(rows[::2], rows[1::2], strict=True):
        for row in (left, right):
            validate(row)
            for k in ("mode", "sha256", "exchanges", "warmup", "server_cpu", "client_cpu"):
                check(row[k] == ref[k], f"mixed {k}")
        for k in ("op", "depth", "name_bytes", "rep"):
            check(left[k] == right[k], f"unmatched {k}")
        group = groups[(left["op"], left["payload_bytes"])]
        index = len(group)
        expected = ("wait", "base") if index % 2 else ("base", "wait")
        check(left["rep"] == index and (left["position"], right["position"]) == (0, 1)
              and (left["role"], right["role"]) == expected, "missing repeat or wrong order")
        group.append((right, left) if index % 2 else (left, right))
    check(len({len(g) for g in groups.values()}) == 1, "partial block")
    for (op, width), pairs in groups.items():
        n = ref["exchanges"]
        summary = dict(mode=ref["mode"], op=op, payload_bytes=width, pairs=len(pairs),
                       exchanges_per_leg=n, batch_depth=pairs[0][0]["depth"])
        for key in METRICS[ref["mode"]]:
            divisor = 1 if key.startswith("batch_") else n
            values = [tuple(row[key] / divisor for row in pair) for pair in pairs]
            ratios = [b / a for a, b in values]
            label = key if divisor == 1 and key.startswith("batch_") else key + "_per_exchange"
            summary[label] = dict(base=median(a for a, _ in values), wait=median(b for _, b in values),
                                  wait_over_base=median(ratios), fewer=sum(r < 1 for r in ratios))
        yield summary


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("reports", nargs="+", type=Path)
    p.add_argument("--mode", choices=METRICS)
    p.add_argument("--n", type=int)
    p.add_argument("--warm", type=int)
    p.add_argument("--rep", type=int, help="require the complete run.py schedule")
    p.add_argument("--width", type=int, nargs="+", choices=[52, 1021])
    p.add_argument("--op", nargs="+", choices=DEPTH)
    options = vars(p.parse_args())
    for report in options.pop("reports"):
        for row in replay([json.loads(s) for s in report.read_text().splitlines()], **options):
            print(json.dumps(row, sort_keys=True))
