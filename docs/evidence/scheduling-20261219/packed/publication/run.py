"""Build, measure on a pinned core, or render the paired publication diagnostic."""
import csv
import hashlib
from itertools import product
import os
from pathlib import Path
import random
import shutil
from statistics import median
import subprocess
import sys
import tomllib

HERE = Path(__file__).resolve().parent
BASE = "b42d5a0b96fc4da75cd4a37c413d22b5c5eb251c"
PROFILES = {"default": "false", "fat": "fat"}
CASES = [f"{p}_{t}_8" for p, t in product(("packed", "shuffled"), ("int32", "uint32"))]
KEYS = list(product(PROFILES, CASES, (1, 2, 8)))
BLOCKS = 8
ITERATIONS = 256000
IDENTITY = ("checksum", "wire_fnv1a64", "wire_bytes", "input_count")


def hashes(out):
    return "".join(f"{hashlib.sha256((out / name).read_bytes()).hexdigest()}  {name}\n"
                   for name in PROFILES)


def build(out):
    # Build the same shipping codec even when replaying after later changes.
    source = out / "source"
    source.mkdir(parents=True)
    archive = subprocess.check_output(["git", "archive", BASE, "Cargo.toml", "Cargo.lock",
                                       "build.rs", "src"], cwd=HERE.parents[4])
    subprocess.run(["tar", "-x", "-C", source], input=archive, check=True)
    manifest = source / "Cargo.toml"
    package = manifest.read_text().split("[package]", 1)[1]
    manifest.write_text("[workspace]\n[package]" + package.replace(
        "[dev-dependencies]", '[dev-dependencies]\nrustix = { version = "=1.1.5", features = ["time"] }'))
    (source / "examples").mkdir()
    shutil.copyfile(HERE / "driver.rs", source / "examples/publication.rs")

    def dependencies():
        lock = tomllib.loads((source / "Cargo.lock").read_text())
        return {(p["name"], p["version"], p.get("checksum")) for p in lock["package"]}

    pinned = dependencies()
    target = out / "target"
    for name, lto in PROFILES.items():
        env = dict(os.environ, CARGO_INCREMENTAL="0", CARGO_PROFILE_RELEASE_LTO=lto,
                   CARGO_PROFILE_RELEASE_CODEGEN_UNITS="16")
        subprocess.run(["cargo", "build", "--release", "--example", "publication",
                        "--no-default-features", "--features", "std", "--manifest-path", manifest,
                        "--target-dir", target], env=env, check=True)
        assert dependencies() <= pinned, "dependency drift from the repository lockfile"
        shutil.copy2(target / "release/examples/publication", out / name)
    (out / "binaries.sha256").write_text(hashes(out))


def schedule():
    for block in range(BLOCKS):
        keys = list(enumerate(KEYS))
        random.Random(7413 + block).shuffle(keys)
        for index, (profile, case, reads) in keys:
            roles = ("lock", "cell") if (index + block) % 2 == 0 else ("cell", "lock")
            for role in roles:
                yield profile, case, reads, block, role


def measure(out):
    assert len(os.sched_getaffinity(0)) == 1, "pin to one CPU with taskset"
    assert hashes(out) == (out / "binaries.sha256").read_text()
    with (out / "samples.csv").open("x", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(["profile", "case", "reads", "block", "role", "iterations",
                         "cpu_ns", "wall_ns", *IDENTITY])
        for profile, case, reads, block, role in schedule():
            sample = subprocess.check_output([out / profile, case, role, str(reads),
                                              str(ITERATIONS)], text=True)
            writer.writerow([profile, case, reads, block, role, ITERATIONS, *sample.strip().split(",")])


def render(out):
    with (HERE.parent / "reserved/visits.csv").open() as f:
        reference = {r["case"]: tuple(r[k] for k in IDENTITY) for r in csv.DictReader(f)}
    results = {}
    with (out / "samples.csv").open() as f:
        for row, expected in zip(csv.DictReader(f), schedule(), strict=True):
            profile, case, reads, block, role = expected
            assert (row["profile"], row["case"], int(row["reads"]), int(row["block"]),
                    row["role"]) == expected
            assert tuple(row[k] for k in IDENTITY) == reference[case]
            assert int(row["iterations"]) == ITERATIONS
            assert int(row["wall_ns"]) > 0 and int(row["cpu_ns"]) > 0
            pair = results.setdefault((profile, case, reads), {}).setdefault(block, {})
            pair[role] = int(row["cpu_ns"]) / ITERATIONS
    print("Median CPU ns per field. Savings are paired OnceLock minus OnceCell.\n")
    print("| Build | Input | Reads | OnceLock | OnceCell | Saved | Lock first | Cell first | Cell wins |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for key in KEYS:
        pairs = results[key].values()
        saved = [p["lock"] - p["cell"] for p in pairs]
        times = [median(p[role] for p in pairs) for role in ("lock", "cell")]
        times.append(median(saved))
        for first in ("lock", "cell"):
            times.append(median(d for d, p in zip(saved, pairs) if next(iter(p)) == first))
        columns = [*map(str, key), *(f"{v:.2f}" for v in times), f"{sum(d > 0 for d in saved)}/{BLOCKS}"]
        print("| " + " | ".join(columns) + " |")


if __name__ == "__main__":
    {"build": build, "measure": measure, "render": render}[sys.argv[1]](Path(sys.argv[2]).resolve())
