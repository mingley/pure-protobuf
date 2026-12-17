"""Check the partial SX loopback screen, then report paired streaming results."""
from pathlib import Path
from runpy import run_path
from statistics import median
import sys

HERE = Path(__file__).resolve().parent
read = run_path(str(HERE.parents[4] / "bench/sx/server/report.py"))["read"]
CELLS = [(t, load) for t in ("h2c", "tls") for load in ("pingpong", "saturated")]


def collect(root):
    out = {}
    last = 0
    for mode, rep in [("time", i) for i in range(1, 5)] + [("alloc", 1)]:
        for role in (("base", "spare") if rep in (1, 4) else ("spare", "base")):
            prefix = root / f"{mode}-{rep}-{role}"
            with prefix.with_suffix(".jsonl").open() as f:
                rows = read(f)
            if len(rows) != len(CELLS):
                raise ValueError(prefix)
            for t, load in CELLS:
                r = rows["1", t, load, "stream", "pbrs", mode, str(rep)]
                if (r["in_flight"] != (1 if load == "pingpong" else 128)
                        or not 1.99 <= r["seconds"] <= 2.1 or int(r["start"]) <= last):
                    raise ValueError(r)
                last = int(r["start"])
                out.setdefault((t, load, mode, role), []).append(r)
            before, after = [dict(line.split() for line in prefix.with_suffix(s).read_text().splitlines())
                             for s in (".pre", ".post")]
            for key in ("nr_throttled", "throttled_usec"):
                if before[key] != after[key]:
                    raise ValueError(f"{prefix} throttled")
    return out


def report(rows):
    print("| Transport and load | Calls/s | Paired change | Faster | p50 µs | p99 µs | CPU µs/call | Allocations/call | Bytes/call |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for t, load in CELLS:
        def values(metric, fmt, mode="time"):
            return " → ".join(format(median(r[metric] for r in rows[t, load, mode, role]), fmt)
                              for role in ("base", "spare"))
        a, b = [rows[t, load, "time", role] for role in ("base", "spare")]
        ratios = [y["calls_per_s"]/x["calls_per_s"] for x, y in zip(a, b, strict=True)]
        print("| " + " | ".join([t + " " + load, values("calls_per_s", ",.0f"),
              f"{median(ratios)-1:+.2%}", f"{sum(x>1 for x in ratios)}/4",
              values("p50_us", ".1f"), values("p99_us", ".1f"),
              values("server_cpu_us_per_call", ".3f"), values("allocs_per_call", ".3f", "alloc"),
              values("alloc_bytes_per_call", ",.1f", "alloc")]) + " |")


if __name__ == "__main__":
    report(collect(Path(sys.argv[1]) if len(sys.argv) > 1 else HERE))
