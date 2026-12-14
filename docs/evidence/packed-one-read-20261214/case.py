"""Show one operation from the three paired comparisons. Ratios above one favor the denominator."""
import argparse
import contextlib
import io
import os
import re

from compare import HERE, study
from summary import compare


def report(case):
    print(f"{case}  Requests / requested bytes / simulated instructions")
    print("base is main at c910c53. Each trial is an unmerged experiment.")
    base, base_hash = study.work("base", HERE)
    for peer in ("pbrs", "prost"):
        instructions, calls, size = base[f"{peer}/{case}"]
        print(f"{peer:8} {calls:g} / {size:g} / {instructions:g}")
    print("CPU ratios use paired medians. Times are individual p50 / p99 in ns.")
    print("trial       calls/B/Ir     CPU   Prost/base   Prost/trial   base/trial   base ns   trial ns")
    for variant in ("typed", "direct", "first"):
        os.chdir(HERE / variant)
        if study.work("base") != (base, base_hash):
            raise ValueError(f"different baseline in {variant}")
        trial, trial_hash = study.work("trial")
        instructions, calls, size = trial[f"pbrs/{case}"]
        work = f"{calls:g}/{size:g}/{instructions:g}"
        for run in ("paired", "long"):
            # Replay the original sample counts, iterations, binary hashes and CPU checks.
            with contextlib.redirect_stdout(io.StringIO()):
                meta = study.timings(run, None, base_hash | trial_hash)
            a, b, c, _ = compare(".", run)["./" + case]
            samples = study.load(run + "-tails.json.gz")["rows"]
            key = re.sub(r"(\d+)$", r"_\1", case)

            def latency(build):
                data = sorted(t for _, name, peer, rev, points in samples
                              if (name, peer, rev) == (key, "pbrs", build) for t in points)
                return "/".join(str(data[(len(data) * p + 99) // 100 - 1]) for p in (50, 99))

            print(f"{variant:8} {work:>13} {meta['cpu']:6} {a[0]:12.3f} {b[0]:13.3f} "
                  f"{c[0]:12.3f} {latency('base'):>9} {latency('trial'):>10}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("case", choices=study.CASES, nargs="?", default="read1")
    report(parser.parse_args().case)
