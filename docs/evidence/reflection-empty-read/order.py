"""Recheck first reads with the empty and scalar batches in both orders."""
import csv
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
SIDES = ("before", "after")
WIRES = ("empty", "scalar")
WIDTHS = (1, 9, 16, 17, 24, 32, 256, 1024)


def build(run, work):
    # Leave the original probe, results and executables intact.
    probe = shutil.copytree(run / "probe", work / "probe")
    example = probe / "examples" / "order.rs"
    source = (example.parent / "setup.rs").read_text()
    assert source.startswith((HERE / "setup.rs").read_text())
    loop = "for wire in [&[][..], &[8, 1][..]] {"
    assert source.count(loop) == 1
    example.write_text(source.replace(loop, """
            let mut wires = [&[][..], &[8, 1][..]];
            if std::env::args().nth(1).unwrap() == "scalar" { wires.reverse() }
            for wire in wires {"""))
    pins = dict(line.split("=", 1) for line in (HERE / "rerun.sh").read_text().splitlines()
                if line.startswith(("start=", "updated=")))
    env = dict(os.environ, CARGO_TARGET_DIR=str(run / "target"), RUSTUP_TOOLCHAIN="1.100.0",
               CARGO_PROFILE_RELEASE_DEBUG="1", CARGO_INCREMENTAL="0")
    for side, pin in zip(SIDES, ("start", "updated"), strict=True):
        src = subprocess.check_output(["git", "show", pins[pin] + ":src/dynamic.rs"], cwd=HERE)
        (probe / "pbrs-0.2.4/src/dynamic.rs").write_bytes(src)
        subprocess.run(["cargo", "build", "--release", "--locked", "--example", "order"],
                       cwd=probe, env=env, check=True)
        shutil.copy(run / "target/release/examples/order", work / side)


def capture(run):
    assert len(os.sched_getaffinity(0)) == 1
    with TemporaryDirectory(dir=run) as tmp:
        work = Path(tmp)
        build(run, work)
        samples = {}
        for i in range(8):
            for first in (WIRES if i % 2 == 0 else WIRES[::-1]):
                for side in (SIDES if i % 4 in (0, 3) else SIDES[::-1]):
                    output = subprocess.check_output([work / side, first], text=True)
                    rows = [r for r in csv.reader(output.splitlines()) if r[0] == "fresh"]
                    assert len(rows) == 2 * len(WIDTHS) and rows[0][2] == first
                    for _, width, wire, n, elapsed in rows:
                        samples.setdefault((width, wire, first, side, n), []).append(elapsed)
        with (run / "order.csv").open("x") as f:
            writer = csv.writer(f, lineterminator="\n")
            writer.writerow(["fields", "input", "first", "side", "reads",
                             *(f"batch{i}_ns" for i in range(1, 9))])
            for k, times in samples.items():
                writer.writerow([*k, *times])


def report(path):
    with path.open() as f:
        header, *rows = csv.reader(f)
    assert len(header) == 13 and len(rows) == len(WIDTHS) * 8
    costs = {}
    for w, wire, first, side, n, *times in rows:
        assert len(times) == 8 and min(map(int, times)) > 0
        assert int(n) == min(256, max(8, 2048 // int(w)))
        costs[int(w), wire, first, side] = median(map(int, times)) / int(n)
    print("Fresh pools, CPU ns/read before/after by batch order")
    for w in WIDTHS:
        for wire in WIRES:
            for first in WIRES:
                pair = "/".join(f"{costs[w, wire, first, s]:.1f}" for s in SIDES)
                print(w, wire, first + "-first", pair)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--capture":
        run = Path(sys.argv[2]).resolve()
        capture(run)
        report(run / "order.csv")
    elif len(sys.argv) == 1:
        report(HERE / "order.csv")
    else:
        raise SystemExit("usage: order.py [--capture RUN_DIRECTORY]")
