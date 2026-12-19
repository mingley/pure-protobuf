"""Summarize paired native changes and untraced scheduled calls."""
from collections import defaultdict
import csv
from pathlib import Path
from statistics import median
import sys


def changes(path):
    groups = defaultdict(dict)
    with path.open() as f:
        for row in csv.DictReader(f):
            work = row["shape"], int(row["stream_messages"])
            block = groups[work].setdefault(int(row["repeat"]), {})
            pair = row["client"][0] + row["server"][0]
            if pair in block:
                raise ValueError("duplicate endpoint pair")
            block[pair] = row

    for key, group in sorted(groups.items()):
        def ratios(peer, field, baseline="bb"):
            return [float(block[peer][field]) / float(block[baseline][field])
                    for block in group.values()]

        def delta(peer, field):
            return f"{median(ratios(peer, field)) - 1:+.1%}"

        fixed = "tb" in group[0]
        roles = "bnt" if fixed else "bn"
        if set(group) != set(range(6 if fixed else 8)):
            raise ValueError("missing block")
        for rows in group.values():
            if set(rows) != {a + b for a in roles for b in roles}:
                raise ValueError("missing endpoint pair")
            if len({(r["calls"], r["client_cpus"], r["server_cpus"]) for r in rows.values()}) != 1:
                raise ValueError("unmatched paired block")
        print(*key, *(delta(p, "rpc_s") for p in ("nb", "bn", "nn")),
              f'{sum(r > 1 for r in ratios("nn", "rpc_s"))}/{len(group)}',
              *(delta("nn", k) for k in ("client_cpu_s", "server_cpu_s", "p99_ns")))
        if fixed:
            for client in ("b", "t"):
                values = ratios(client + "n", "rpc_s", client + "b")
                print("  server with fixed", "Before" if client == "b" else "Tonic",
                      f"{median(values) - 1:+.1%}", f"{sum(r > 1 for r in values)}/{len(values)}")


def scheduled(path):
    groups = defaultdict(list)
    with path.open() as f:
        for row in csv.DictReader(f):
            groups[int(row["rate"]), row["client"], row["server"]].append(row)
    if set(groups) != {(r, c, s) for r in (3250, 6500)
                       for c in ("before", "native", "tonic") for s in ("before", "native", "tonic")}:
        raise ValueError("missing scheduled endpoint pair")
    for key, group in sorted(groups.items()):
        if len(group) != 6 or len({r["block"] for r in group}) != len(group):
            raise ValueError("incomplete schedule matrix")
        misses = sum(int(r["rejected"]) for r in group)
        offered = sum(int(r["offered"]) for r in group)
        if sum(int(r["completed"]) for r in group) + misses != offered:
            raise ValueError("missing offers")
        print(*key, f"{misses}/{offered}", *(
            "—" if misses else round(median(int(r[k]) for r in group) / 1000)
            for k in ("first_p99_ns", "p99_ns")))


if __name__ == "__main__":
    for name in sys.argv[1:]:
        file = Path(name)
        print(file.name)
        with file.open() as source:
            paced = "rate" in next(csv.reader(source))
        if paced:
            print("rate client server rejected/offered first-p99-us e2e-p99-us")
            scheduled(file)
        else:
            print("shape count client-only server-only both wins client-CPU server-CPU p99")
            changes(file)
