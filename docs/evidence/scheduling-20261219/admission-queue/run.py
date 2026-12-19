"""Compare admission registration in isolation, using the two production method bodies."""
import csv
import hashlib
from itertools import product
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
SOURCE = "pbrs-grpc/src/h2_backend/proto/streams/counts.rs"
BUILDS = {"before": "0d0fa72260af88e87afe5767788a6996c3534a0e",
          "reuse": "86be246fda6c9f1db4e5deb04d6b557778dc1bfb"}
CASES = list(product(["burst", "repoll", "replace", "cancel"], [1, 8, 64, 256, 1024]))
BLOCKS = 10


def build(out):
    for label, commit in BUILDS.items():
        src = subprocess.check_output(["git", "show", f"{commit}:{SOURCE}"], text=True)
        # Keep the two fields that these methods use and the actual WakeBatch.
        start = src.index("/// A replacement")
        end = src.index("    /// Acting as a client", start)
        body = src[start:end].replace("#[derive(Debug)]\npub(super) struct Counts",
                                      "#[derive(Debug, Default)]\npub(super) struct Counts")
        start = src.index("    pub fn wait_send_capacity(")
        end = src.index("    /// Increments the number", start)
        queue = body + "}\nimpl Counts {\n" + src[start:end] + "}\n"
        root = out / label
        (root / "src").mkdir(parents=True)
        (root / "Cargo.toml").write_text(
            '[package]\nname = "admission"\nversion = "0.1.0"\nedition = "2024"\n'
            '[dependencies]\natomic-waker = "=1.1.2"\n[workspace]\n')
        (root / "src/main.rs").write_bytes((HERE / "driver.rs").read_bytes())
        (root / "src/queue.rs").write_text(queue)
        subprocess.run(["cargo", "build", "--release", "--target-dir", root / "target"],
                       cwd=root, check=True)
        binary = root / "target/release/admission"
        print(label, commit, hashlib.sha256(binary.read_bytes()).hexdigest())


def measure(out):
    def run(label, name, n, count):
        return int(subprocess.check_output([out / label / "target/release/admission",
                                            name, str(n), str(count)]))

    with (out / "samples.csv").open("x", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["case", "waiters", "block", "build", "rounds", "ns"])
        for block in range(BLOCKS):
            keys = CASES.copy()
            random.Random(5051 + block).shuffle(keys)
            for name, n in keys:
                # The same work per arm, with CPU time bounded for large queues.
                count = max(31, 240000 // n // (1 + n // 96)) | 1
                order = list(BUILDS)
                if (block + CASES.index((name, n))) % 2:
                    order.reverse()
                for label in order:
                    run(label, name, n, 3)
                    elapsed = run(label, name, n, count)
                    w.writerow([name, n, block, label, count, elapsed])
                f.flush()


def report(out):
    d = {}
    for r in csv.DictReader((out / "samples.csv").open()):
        name, n = r["case"], int(r["waiters"])
        group = d.setdefault((name, n), {}).setdefault(int(r["block"]), {})
        assert r["build"] in BUILDS and r["build"] not in group
        assert int(r["ns"]) > 0
        group[r["build"]] = (int(r["rounds"]), int(r["ns"]))
    assert set(d) == set(CASES)
    print("| Work | Waiters | Before ns | Reuse ns | Before/reuse | Wins |")
    print("| --- | ---: | ---: | ---: | ---: | ---: |")
    for name, n in CASES:
        groups = d[name, n]
        assert set(groups) == set(range(BLOCKS))
        rates = {b: [] for b in BUILDS}
        for block, row in groups.items():
            assert len(row) == 2 and len({x[0] for x in row.values()}) == 1
            for b, (count, ns) in row.items():
                rates[b].append(ns / (n * count))
        ratios = [a / b for a, b in zip(*rates.values())]
        print(f"| {name} | {n} | {median(rates['before']):.1f} | {median(rates['reuse']):.1f} | "
              f"{median(ratios):.3f}× | {sum(x > 1 for x in ratios)}/{BLOCKS} |")


if __name__ == "__main__":
    action = {"build": build, "measure": measure, "report": report}[sys.argv[1]]
    action(Path(sys.argv[2]).resolve())
