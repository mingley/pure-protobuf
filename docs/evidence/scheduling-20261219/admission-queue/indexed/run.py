"""Compare admission registration in isolation, using the two production method bodies."""
import csv
import hashlib
from itertools import product
from pathlib import Path
import os
import random
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
SOURCE = "pbrs-grpc/src/h2_backend/proto/streams/counts.rs"
BUILDS = {"before": "48abf11b7ea735897aafdcc0e627f1ac67910aba",
          "reuse": "9e188dc06ea1bbdaa3424bae50689e689ef2d550"}
CASES = list(product(["burst", "repoll", "replace", "cancel"], [1, 2, 8, 31, 64, 257, 1024]))
BLOCKS = 10


def source(commit):
    if not commit.endswith(".patch"):
        return subprocess.check_output(["git", "show", f"{commit}:{SOURCE}"], text=True)
    # An isolated index keeps the disabled prototypes out of the checkout.
    with TemporaryDirectory() as tmp:
        env = dict(os.environ, GIT_INDEX_FILE=f"{tmp}/index")
        subprocess.run(["git", "read-tree", BUILDS["before"]], env=env, check=True)
        subprocess.run(["git", "apply", "--cached", commit], env=env, check=True)
        return subprocess.check_output(["git", "show", f":{SOURCE}"], text=True, env=env)


def build(out, trial=None):
    builds = BUILDS.copy()
    guarded = trial == "guarded"
    if trial == "batch":
        builds["reuse"] = "54f2b2fa76a80d67f60b08d18d11393de352acf7"
    elif trial and not guarded:
        assert trial in ("one", "two", "three")
        builds["reuse"] = str(HERE / "pilots" / trial / "trial.patch")
    for label, commit in builds.items():
        src = source(commit)
        # Keep the queue fields, token type and actual WakeBatch.
        start = src.index("/// A replacement")
        end = src.index("    /// Acting as a client", start)
        body = src[start:end].replace("#[derive(Debug)]\npub(super) struct Counts",
                                      "#[derive(Debug, Default)]\npub(super) struct Counts")
        start = src.index("    pub fn wait_send_capacity(")
        end = src.index("    /// Increments the number", start)
        queue = body + "}\nimpl Counts {\n" + src[start:end] + "}\n"
        # Mirror the saturated branch. Early trials took a borrowed Context
        # directly. The final branch compares before cloning and moves the
        # displaced waker out of the lock. In guarded mode see guarded.rs.
        pilot = trial in ("one", "two", "three")
        if not pilot:
            token = "Arc<atomic_waker::AtomicWaker>"
            body = "self.wait_send_capacity(cx, slot);"
            if label == "reuse":
                token = "Admission"
                body = "if slot.as_ref().is_some_and(|w| w.will_wake(cx.waker())) { return; }"
                if trial == "batch":
                    body += " self.wait_send_capacity(cx.waker().clone(), slot);"
                else:
                    body += " drop(self.wait_send_capacity(cx.waker().clone(), slot));"
            queue += (f"impl Counts {{ fn park(&mut self, cx: &Context<'_>, slot: &mut Option<{token}>)"
                      f" {{ {body} }} }}\n")
        root = out / label
        (root / "src").mkdir(parents=True)
        (root / "Cargo.toml").write_text(
            '[package]\nname = "admission"\nversion = "0.1.0"\nedition = "2024"\n'
            '[dependencies]\natomic-waker = "=1.1.2"\nslab = "=0.4.12"\n[workspace]\n')
        driver = (HERE / "driver.rs").read_text()
        flags = []
        if pilot:
            driver = driver.replace("counts.park(", "counts.wait_send_capacity(")
        if guarded:
            # Match the mutex acquisition order of each saturated branch.
            with (root / "Cargo.toml").open("a") as f:
                f.write('[dependencies.libc]\nversion = "=0.2.189"\n[features]\nbefore = []\n')
            if label == "before":
                flags.extend(["--features", "before"])
            path = SOURCE.replace("counts.rs", "lock.rs")
            code = subprocess.check_output(["git", "show", f"{commit}:{path}"])
            (root / "src/lock.rs").write_bytes(code)
            driver = "mod lock;\n" + driver.replace("Counts::default()", "Guarded::default()")
            start = driver.index("        let poll =")
            end = driver.index('        if op != "burst"', start)
            driver = driver[:start] + """
        let poll = |state: &mut Guarded, slot: &mut _, i: usize| {
            state.park(&Context::from_waker(&handles[i]), slot);
        };
        let drain = |state: &mut Guarded| state.drain();
""" + driver[end:]
            queue += (HERE / "guarded.rs").read_text()
        (root / "src/main.rs").write_text(driver)
        (root / "src/queue.rs").write_text(queue)
        subprocess.run(["cargo", "build", "--release", "--target-dir", root / "target", *flags],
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
                count = max(21, 155000 // n // (1 + n // 96)) | 1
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
    action(Path(sys.argv[2]).resolve(), *sys.argv[3:])
