"""Rebuild archived Rust and official C/C++ clone consumers without changing the checkout."""

import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile


BASE = "8b95739767445025618c5c793e3d88cc6cd3918c"
CANDIDATE = "2f343bbb052f8c63de102955f5bdf50349e626e2"
HERE = Path(__file__).resolve().parent
ARMS = ("base", "candidate", "upb", "cpp")
SHAPES = ("empty", "scalars", "name", "name8", "node4")
PATHS = [
    "Cargo.toml", "Cargo.lock", "build.rs", "README.md", "src", "vendor", "examples",
    "protobuf-tonic", "pbrs-grpc", "proto/codec_cases.proto", "tonic-bench",
    "docs/evidence/kernel-upb-lifecycle-20261207/stages/meter.c",
    "docs/evidence/kernel-upb-lifecycle-20261207/cpp/packages.json",
]
FIXTURES = {
    "wire.bin": ("08071003180120012880e2cfaa0631000000000000f83f",
                 "0cf288e21b4b02780f0cb7777586e29299c064dec1ec4cd9fb10636e100c6cd6"),
    "node4.bin": ("0801120a08021206080312020804",
                  "9ead82001668348802d9016de7c5ad61320cacd92b4ab55f2f483c0e77ded063"),
}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_hash(path, expected):
    actual = digest(path)
    if actual != expected:
        raise ValueError(f"{path}: expected {expected}, got {actual}")


def output(*cmd, **kwargs):
    return subprocess.check_output(cmd, text=True, **kwargs).strip()


def prepare(repo, work, candidate):
    versions = {"base": BASE, "candidate": output("git", "-C", repo, "rev-parse", "--verify", candidate + "^{commit}")}
    for arm, ref in versions.items():
        tree = work / arm / "checkout"
        tree.mkdir(parents=True)
        with subprocess.Popen(["git", "-C", repo, "archive", ref, "--", *PATHS], stdout=subprocess.PIPE) as archive:
            subprocess.run(["tar", "-xf", "-", "-C", tree], stdin=archive.stdout, check=True)
            if archive.wait():
                raise RuntimeError(f"git archive failed for {ref}")
    baseline = work / "base/checkout"
    binding = baseline / "tonic-bench/checked_v4/codec_cases.u.pb.rs"
    check_hash(binding, "e46337aa57e11739e462f56fcedcf8f0553fb7a8933356a239893a7f2c0d35af")
    check_hash(baseline / "proto/codec_cases.proto", "9e208951e54267cce75193bc763b0c0cf5bdac7b79e21808a0ea9cbe13348256")
    fixtures = work / "fixtures"
    fixtures.mkdir()
    for name, (wire, checksum) in FIXTURES.items():
        (fixtures / name).write_bytes(bytes.fromhex(wire))
        check_hash(fixtures / name, checksum)
    for arm, ref in versions.items():
        consumer = work / arm / "consumer"
        src = consumer / "src"
        src.mkdir(parents=True)
        for name in ("Cargo.toml", "Cargo.lock"):
            shutil.copyfile(HERE / "rust" / name, consumer / name)
        for name in ("main.rs", "meter.rs"):
            shutil.copyfile(HERE / "rust" / name, src / name)
        shutil.copyfile(binding, src / "cases.rs")
        for name in FIXTURES:
            shutil.copyfile(fixtures / name, src / name)
        layout = work / arm / "checkout/src/runtime/layout.rs"
        if ref in (BASE, CANDIDATE):
            check_hash(layout, {BASE: "a959010ce2b0565546e624eaaf403c17475983684a8efa36031bd2c25306f65d",
                                CANDIDATE: "6fe44a663cc905f5d1634e7e89dcf05649e4f05cdb87f90c87abbcc2d09fa479"}[ref])
        print(f"{arm}: {ref}  layout.rs {digest(layout)}", flush=True)
    (work / "revisions.json").write_text(json.dumps(versions, indent=2) + "\n")


def materialize_cpp(package_dir, baseline, target):
    lock = baseline / "docs/evidence/kernel-upb-lifecycle-20261207/cpp/packages.json"
    target.mkdir()
    for name, checksum in json.loads(lock.read_text()).items():
        package = package_dir / name
        check_hash(package, checksum)
        with zipfile.ZipFile(package) as archive:
            payload, = [p for p in archive.namelist() if p.startswith("pkg-")]
            data = subprocess.check_output(["zstd", "-qd", "-c"], input=archive.read(payload))
        subprocess.run(["tar", "-xf", "-", "--no-same-owner", "-C", target], input=data, check=True)
    return target


def build(work, args):
    baseline = work / "base/checkout"
    target = work / "target"
    env = {**os.environ, "CARGO_TARGET_DIR": str(target)}
    cargo = ["cargo", "+1.100.0", "build", "--locked", "--release"]
    timers, meters = {}, {}
    for arm in ("base", "candidate"):
        manifest = work / arm / "consumer/Cargo.toml"
        for instrumented in (False, True):
            tail = ["--features", "meter"] if instrumented else []
            subprocess.run([*cargo, "--manifest-path", manifest, *tail], check=True, env=env)
            kind = "meter" if instrumented else "time"
            dest = work / f"{arm}-{kind}"
            shutil.copy2(target / "release/pbrs-kernel-lifecycle", dest)
            subprocess.run([dest, "verify"], check=True)
            (meters if instrumented else timers)[arm] = dest

    archive = args.upb_archive
    if archive is None:
        subprocess.run([*cargo, "--manifest-path", baseline / "tonic-bench/Cargo.toml",
                        "-p", "protobuf@4.35.1-release"], check=True, env=env)
        archive, = (target / "release/build").rglob("liblibupb.a")
    package = args.upb_crate
    if package is None:
        cache = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry/cache"
        package = next(cache.glob("*/protobuf-4.35.1-release.crate"), None)
    if package is None:
        raise ValueError("supply --upb-crate or populate the Cargo registry cache")
    c_dir = work / "upb"
    archive_source = "captured" if args.upb_archive else "rebuilt-by-locked-cargo"
    subprocess.run(["bash", HERE / "c-upb/build.sh", baseline, work / "fixtures", package, archive,
                    c_dir, archive_source], check=True)
    timers["upb"], meters["upb"] = c_dir / "peer", c_dir / "peer-meter"

    sysroot = args.cpp_sysroot or materialize_cpp(args.cpp_packages, baseline, work / "cpp-sysroot")
    cpp = work / "cpp"
    subprocess.run(["bash", HERE / "cpp/build.sh", baseline / "proto/codec_cases.proto", sysroot, cpp], check=True)
    subprocess.run([sys.executable, HERE / "cpp/verify.py", cpp], check=True)
    subprocess.run(["bash", HERE / "cpp/allocation/build.sh", HERE / "cpp/copy.cc", cpp, cpp / "meter"], check=True)
    timers["cpp"], meters["cpp"] = cpp / "copy-cpp", cpp / "meter/copy-cpp"
    subprocess.run([sys.executable, HERE / "cpp/verify.py", cpp, meters["cpp"]], check=True)
    record = {arm: {k: digest(exes[arm]) for k, exes in (("time", timers), ("meter", meters))} for arm in ARMS}
    (work / "binaries.json").write_text(json.dumps(record, indent=2) + "\n")
    return timers, meters


def count(meters, work):
    with (work / "allocations.csv").open("x", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(["arm", "stage", "iterations", "requests", "requested_bytes", "frees"])
        for arm in ARMS:
            for stage in SHAPES:
                for n in (256, 512):
                    values = [int(x) for x in output(meters[arm], stage, str(n)).split(",")]
                    if len(values) != 3:
                        raise ValueError(f"invalid meter result: {arm}/{stage}")
                    writer.writerow([arm, stage, n, *values])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", required=True, type=Path)
    parser.add_argument("--work", required=True, type=Path, help="fresh or empty scratch directory")
    parser.add_argument("--ref", default=CANDIDATE, help="candidate git revision, pinned captured commit by default")
    parser.add_argument("--prepare", action="store_true", help="materialize and verify source inputs only")
    parser.add_argument("--cpu", type=int, help="also measure two 16-block timing captures on this allowed CPU")
    parser.add_argument("--upb-crate", type=Path)
    parser.add_argument("--upb-archive", type=Path, help="reuse the captured C archive or rebuild it with locked Cargo")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--cpp-sysroot", type=Path, help="previously provisioned conda-forge toolchain sysroot")
    group.add_argument("--cpp-packages", type=Path, help="directory containing the five pinned .conda packages")
    args = parser.parse_args()
    if not args.prepare and not (args.cpp_sysroot or args.cpp_packages):
        parser.error("choose --cpp-sysroot or --cpp-packages for a build")
    if args.prepare and args.cpu is not None:
        parser.error("--prepare and --cpu cannot be combined")
    if args.cpu is not None and args.cpu not in os.sched_getaffinity(0):
        parser.error("choose a CPU allowed by the current process affinity")
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    if any(work.iterdir()):
        parser.error("--work must be an empty directory")
    prepare(args.repo.resolve(), work, args.ref)
    if args.prepare:
        return
    timers, meters = build(work, args)
    count(meters, work)
    # Imported after preparation to allow copying the script without executing an experiment.
    sys.dont_write_bytecode = True
    from summary import count_rows
    count_rows(work)
    if args.cpu is not None:
        from drive import run
        stat = Path("/sys/fs/cgroup/cpu.stat")
        for name in ("first", "repeat"):
            directory = work / name
            directory.mkdir()
            shutil.copyfile(stat, directory / "cgroup-before.txt")
            run(timers, directory / "timings.csv", args.cpu, 16)
            shutil.copyfile(stat, directory / "cgroup-after.txt")
        with (work / "results.md").open("x") as f:
            subprocess.run([sys.executable, HERE / "summary.py", "--data", work], check=True, stdout=f)


if __name__ == "__main__":
    main()
