"""Capture lifetime allocation requests with abstract handles, never persisting process addresses."""
import gzip
import json
import os
from pathlib import Path
import runpy
import sys

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parent
sys.path.insert(0, str(SOURCE))
SCREEN = runpy.run_path(str(SOURCE / "screen.py"))
STAGES = SCREEN["STAGES"]
MEMORY = runpy.run_path(str(SOURCE / "report.py"))["memory"]


def encode(rows, role, reference):
    live = {}
    stages = []
    events = []
    calls = requested = total = peak = 0
    for old, new, size, align in rows[:-len(STAGES)]:
        if old == new == size == align == 0:
            # Delimit all eight stages, including those with no heap activity.
            stage = STAGES[len(stages)]
            expected = reference[role, stage]
            stats = dict(zip(SCREEN["METRICS"], rows[len(rows) - len(STAGES) + len(stages)],
                             strict=True))
            assert stats == expected, (stage, stats, expected)
            assert (calls, requested, total, peak) == tuple(
                expected[x] for x in ("calls", "requested", "live", "peak"))
            stages.append(events)
            events = []
            continue
        if old:
            handle, prev = live.pop(old)
            total -= prev
        else:
            handle = calls
        if new:
            assert new not in live and size > 0
            if role != "upb":
                # On x86-64 System uses malloc for these layouts.
                assert 0 < align <= min(16, size)
            live[new] = (handle, size)
            calls += 1
            total += size
            peak = max(peak, total)
            requested += size
        else:
            assert old and size == 0
        events.append([handle, size])
    assert len(stages) == len(STAGES) and not events
    assert total == (0 if role == "upb" else 288)
    # Model a cold worker lifecycle, including disposal of the TLS arena cache.
    stages.append([[handle, 0] for handle, _ in sorted(live.values())])
    return stages


def main(out):
    os.chdir(out)
    env = os.environ.copy()
    env.pop("LD_PRELOAD", None)
    env.pop("MALLOC_CONF", None)
    jemalloc = Path(os.getenv("JEMALLOC", "/usr/lib/x86_64-linux-gnu/libjemalloc.so.2")).resolve(strict=True)
    inputs = SCREEN["prepare"](runpy.run_path("source/bench/kernel/compare.py"))
    reference = MEMORY(SOURCE / "prefilter")
    result = []
    for (case, mode), args in inputs.items():
        for role in ("base", "compact", "upb"):
            variants = []
            for allocator, settings in (("glibc", env), ("jemalloc", dict(env, LD_PRELOAD=str(jemalloc)))):
                rows = SCREEN["invoke"](role, args, "heap", settings)
                variants.append(encode(rows, role, reference[allocator, case, mode]))
            assert variants[0] == variants[1]
            result.append([case, mode, role, variants[0]])
    assert len(result) == 153
    raw = "".join(json.dumps(row, separators=(",", ":")) + "\n" for row in result)
    Path("events.jsonl.gz").write_bytes(gzip.compress(raw.encode(), mtime=0))
    print("Verified all 153 lifetimes on both allocators against every archived snapshot.")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
