"""Repeat warm writes on the original binaries with longer samples."""
import argparse
import os
from pathlib import Path
import random
from statistics import median

from growth import HERE, edits, m, timing

N = 65_536


def repeat(folder, record, trial):
    for link in m.LINKS:
        for label in ("times", "swap"):
            step = m.load(folder / f"{label}-{link}.json.gz")
            cpu = step["cpu"]
            source = folder / "trial13" if trial else folder
            expected = dict(step["sha256"])
            if trial:
                # The earlier candidate used the same baseline and CPU assignments.
                _, expected["bounded"] = m.check(source / link)
            name = f"writes-{label}-{link}"
            if record:
                os.sched_setaffinity(0, {cpu})
                paths = {b: Path(b) / link for b in timing.BUILDS}
                hashes = {b: m.collect.hashes_at(path) for b, path in paths.items()}
                samples = {c: {b: [] for b in paths} for c in edits}
                for block in range(m.collect.BLOCKS):
                    rng = random.Random(9137 + block // 2)
                    for c in rng.sample(edits, len(edits)):
                        order = rng.sample(timing.BUILDS, 2)
                        for b in order[::-1 if block % 2 else 1]:
                            cmd = [paths[b] / "field.time", *m.collect.args(f"{c}/pbrs/write"), str(N)]
                            process, wall, calls, size = m.collect.output(cmd).split(",")
                            if calls or size:
                                raise ValueError("expected the timing binary")
                            samples[c][b].append([int(process), int(wall)])
                m.collect.save(name, cpu=cpu, sha256=hashes, iterations=N, rows=samples)
            data = m.load(source / f"{name}.json.gz")
            if (data["sha256"] != expected or data["cpu"] != cpu
                    or data["iterations"] != N or set(data["rows"]) != set(edits)):
                raise ValueError(f"mismatched repeat in {name}")
            for case, row in data["rows"].items():
                base, new = (row[b] for b in timing.BUILDS)
                for run in (base, new):
                    if len(run) != m.collect.BLOCKS or any(len(v) != 2 or min(v) <= 0 for v in run):
                        raise ValueError(f"bad repeat for {case}")
                ratios = [median(a[i] / b[i] for a, b in zip(base, new)) for i in (0, 1)]
                print(link, cpu, case, *(f"{v:.3f}" for v in ratios))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--record", action="store_true")
    mode.add_argument("--trial", action="store_true", help="replay the rejected 13-slot trial")
    parser.add_argument("--results", type=Path, default=HERE)
    args = parser.parse_args()
    repeat(Path.cwd() if args.record else args.results, args.record, args.trial)
