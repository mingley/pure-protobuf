"""Verify saved UK-07v profiles, heap counters, schedules and CPU ratios."""
from pathlib import Path
from statistics import median
import subprocess
import sys

PRIOR = Path("docs/evidence/kernel-packed-decode")
sys.path.insert(0, str(PRIOR))
import timing


def report(folder, sizes):
    def counters(name):
        return {k: int(v) for k, v in (s.split() for s in (folder / name).read_text().splitlines())}

    before, after = counters("pre"), counters("post")
    assert before["usage_usec"] < after["usage_usec"]
    for k in ("nr_throttled", "throttled_usec"):
        assert before[k] == after[k], (folder.name, k)
    rows = timing.read(folder, sizes)
    print(folder.name, len(rows), "blocks, no new cgroup throttling")
    print("case, CPU ns stock / repeat / grouped / C, paired stock / grouped and C / grouped,"
          " wins over stock, >=1.5x C, batch p50 and p99 ns per operation")
    for name, n in sizes.items():
        samples = [row for row in rows if row["case"] == name]
        assert len(samples) == 24
        for row in samples:
            for arm in timing.ARMS:
                assert all(type(x) is int for x in row[arm])
        cpu, p50, p99 = ([round(median(r[k][i] for r in samples) / scale, 2)
                          for k in timing.ARMS] for i, scale in enumerate((256 * n, n, n)))
        stock, peer = ([r[k][0] / r["fast"][0] for r in samples] for k in ("base", "upb"))
        print(name, cpu, round(median(stock), 4), round(median(peer), 4),
              sum(x > 1 for x in stock), sum(x >= 1.5 for x in peer), p50, p99)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Enable Python assertions")
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent
    subprocess.run([sys.executable, "-B", PRIOR / "by-value/check.py", root], check=True)
    report(root / "focus", {k: timing.SIZES[k] for k in timing.FOCUS})
    report(root / "all", timing.SIZES)
