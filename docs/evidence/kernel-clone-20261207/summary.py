"""Validate the balanced captures and render the published tables using the Python standard library."""

import argparse
import csv
import hashlib
import json
from pathlib import Path
from statistics import median


STAGES = {"empty": 180000, "scalars": 120000, "name": 80000, "name8": 48000, "node4": 62000}
ARMS = ["base", "candidate", "upb", "cpp"]
PEERS = ["base", "upb", "cpp"]
LABEL = {"base": "Rust baseline", "candidate": "Rust candidate", "upb": "C upb", "cpp": "C++"}
BLOCKS = range(16)


def read_csv(path):
    with path.open(newline="") as data:
        return list(csv.DictReader(data))


def read_capture(directory):
    samples = {}
    rows = read_csv(directory / "timings.csv")
    for row in rows:
        block = int(row["block"])
        stage, arm = row["stage"], row["arm"]
        stage_index = list(STAGES).index(stage)
        position = (stage_index - block) % len(STAGES)
        order = ARMS.copy()
        shift = (block + stage_index) % len(ARMS)
        order = order[shift:] + order[:shift]
        if block // len(ARMS) % 2:
            order.reverse()
        n = int(row["iterations"])
        key = (stage, arm, block)
        if (block not in BLOCKS or n != STAGES[stage] or key in samples
                or int(row["stage_position"]) != position or int(row["arm_position"]) != order.index(arm)):
            raise ValueError(f"invalid block, iterations or order: {row}")
        clocks = [int(row[k]) for k in ("cpu_ns", "wall_ns")]
        if min(clocks) <= 0:
            raise ValueError(f"nonpositive clock: {row}")
        samples[key] = [clock / n for clock in clocks]
    if len(samples) != len(STAGES) * len(ARMS) * len(BLOCKS):
        raise ValueError(f"incomplete capture: {directory}")
    return samples


def count_rows(directory):
    rows = read_csv(directory / "allocations.csv")
    by_key = {}
    for row in rows:
        arm, stage, n = row["arm"], row["stage"], int(row["iterations"])
        key = (arm, stage, n)
        if key in by_key or stage not in STAGES or arm not in ARMS or n not in (256, 512):
            raise ValueError(f"invalid allocation row: {row}")
        by_key[key] = [int(row[col]) for col in ("requests", "requested_bytes", "frees")]
    observed_arms = [arm for arm in ARMS if any(key[0] == arm for key in by_key)]
    if observed_arms != ARMS:
        raise ValueError("missing allocator arm")
    counts = {}
    for stage in STAGES:
        for arm in observed_arms:
            a, b = by_key[arm, stage, 256], by_key[arm, stage, 512]
            if b != [2 * k for k in a] or any(k < 0 or k % 256 for k in a):
                raise ValueError(f"batch counts disagree for {stage}/{arm}")
            counts[arm, stage] = [k // 256 for k in a]
    return counts


def stat(path):
    return {key: int(value) for key, value in (line.split() for line in path.read_text().splitlines())}


def report(directory, captures):
    out = ["# Generated clone results", "",
           "CPU and wall measurements are nanoseconds per complete clone and drop. Each cell shows the median of 16 process batches. Stage order rotates and arm order alternates within each block. Each arm warms up with one eighth of its measured iteration count. Every recorded row is included.", ""]
    for label, subdir in captures:
        samples = read_capture(subdir)
        before, after = (stat(subdir / f"cgroup-{t}.txt") for t in ("before", "after"))
        src = (subdir / "timings.csv").relative_to(directory)
        out += [f"## {label}", "",
                f"[320 raw process samples]({src}) · [cgroup before]({src.parent}/cgroup-before.txt) · [cgroup after]({src.parent}/cgroup-after.txt)", "",
                "| Stage | Copies per batch | Rust baseline CPU / wall | Rust candidate CPU / wall | C upb CPU / wall | C++ CPU / wall |",
                "|---|---:|---:|---:|---:|---:|"]
        for stage, n in STAGES.items():
            costs = []
            for arm in ARMS:
                med = [median(samples[stage, arm, block][clock] for block in BLOCKS) for clock in (0, 1)]
                costs.append(f"{med[0]:.1f} / {med[1]:.1f}")
            out.append("| " + " | ".join([stage, f"{n:,}", *costs]) + " |")
        out += ["", "Each ratio divides comparator cost by Rust candidate cost in the same block. A value above 1 means the candidate used less time. Columns give the full median, first eight and last eight block medians, then the number of individual blocks the candidate won.", "",
                "| Stage | Comparator | CPU ratio full / first / last | CPU wins / 16 | Wall ratio full / first / last | Wall wins / 16 |",
                "|---|---|---:|---:|---:|---:|"]
        for stage in STAGES:
            for peer in PEERS:
                cells = [stage, LABEL[peer]]
                for clock in (0, 1):
                    ratios = [samples[stage, peer, b][clock] / samples[stage, "candidate", b][clock] for b in BLOCKS]
                    cells.append(" / ".join(f"{m:.3f}" for m in (median(ratios), median(ratios[:8]), median(ratios[8:]))))
                    cells.append(str(sum(r > 1 for r in ratios)))
                out.append("| " + " | ".join(cells) + " |")
        wall_over_cpu = [wall / cpu for cpu, wall in samples.values()]
        delta = {key: after[key] - before[key] for key in ("nr_periods", "nr_throttled", "throttled_usec")}
        out += ["", f"The cgroup recorded {delta['nr_throttled']} throttled periods across {delta['nr_periods']} periods and {delta['throttled_usec']:,} µs of additional throttled time. Across the 320 process batches, median wall/CPU was {median(wall_over_cpu):.3f} and the maximum was {max(wall_over_cpu):.3f}. The cgroup counters include other processes.", ""]

    counts = count_rows(directory)
    out += ["## Allocation requests per clone", "",
            "Cells give positive allocation requests / requested bytes / frees. Every total at 512 clones exactly doubled the corresponding total at 256. Rust counts global heap requests including reallocations, C upb counts its global allocator, and C++ counts global operator new/delete calls including calls from its shared protobuf library. Requested bytes exclude allocator bookkeeping and retained capacity. [Raw totals](allocations.csv) · [C++ counter controls](cpp/allocation/README.md)", "",
            "| Stage | Rust baseline | Rust candidate | C upb | C++ |", "|---|---:|---:|---:|---:|"]
    for stage in STAGES:
        cells = [stage]
        for arm in ARMS:
            cell = counts.get((arm, stage))
            cells.append(" / ".join(f"{k:,}" for k in cell) if cell else "Unmeasured")
        out.append("| " + " | ".join(cells) + " |")
    return "\n".join(out) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data", type=Path, default=Path(__file__).resolve().parent)
    parser.add_argument("--check", type=Path, help="verify byte-for-byte agreement with the saved Markdown")
    parser.add_argument("--capture", action="append", help="subdirectory to summarize; repeat for multiple captures")
    args = parser.parse_args()
    captures = [(name.capitalize() + " capture", args.data / name) for name in (args.capture or ["first", "repeat"])]
    content = report(args.data, captures)
    if args.check:
        manifest = args.data / "capture.json"
        if manifest.exists():
            for rel, expected in json.loads(manifest.read_text())["packet_sha256"].items():
                if hashlib.sha256((args.data / rel).read_bytes()).hexdigest() != expected:
                    raise SystemExit(f"captured source or result digest differs: {rel}")
        if content != args.check.read_text():
            raise SystemExit("summary differs from saved file")
    else:
        print(content, end="")


if __name__ == "__main__":
    main()
