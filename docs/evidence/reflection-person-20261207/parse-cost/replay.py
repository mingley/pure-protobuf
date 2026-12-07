"""Analyze captured rows, or build and replay both public reflection consumers in scratch."""

import argparse
import csv
import hashlib
import io
import itertools
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess
import sys
import tarfile

EVIDENCE = Path(__file__).resolve().parent
ORIGINAL_BENCHMARK = EVIDENCE.parent
BASELINE_COMMIT = "6a02108ebf9ce3220cdd173ca0d4320b33dde681"
DESCRIPTOR_SHA256 = "76ecf4e9c3f72b21efcc20613cd1241e11008b97a1610e4098c2c405606260e0"
PROTOTYPE_SHA256 = "fb0fae879a6c02adfa651ecd10946c6a5307e7afb3a180682702acfad008c6e6"
PATCHED_SOURCES = {
    "src/dynamic.rs": "8bbe3693af34b34dd67243fdcc0d8b79381c35c46dc276023c404e327c8895b5",
    "src/table.rs": "47814e0da1b44b0412a5e4a950fab59f8510c8eb426f8c3e3bd85e9a96b59c21",
}
SOURCE_PATHS = (
    "Cargo.toml", "Cargo.lock", "README.md", "src", "build.rs", "clippy.toml",
    "rustfmt.toml", "vendor/google/conformance_fds.bin", "protobuf-tonic",
    "pbrs-grpc", "examples",
)

ORIGINAL_ITERATIONS = {"first-pool": 1, "repeat-pool": 3_000, "read": 100_000, "edit": 100_000}
ORIGINAL_WARM_ORDERS = tuple(itertools.permutations(("repeat-pool", "read", "edit")))
PROFILE_ITERATIONS = {
    "construct": 100_000,
    "stored_name": 300_000,
    "empty": 100_000,
    "unknown_only": 80_000,
    "known_name": 50_000,
    "person_name": 50_000,
    "person_edit": 40_000,
    "many_unknown": 40_000,
    "nested": 35_000,
    "repeated_sparse": 20_000,
}
PROFILE_STAGES = tuple(PROFILE_ITERATIONS)
PAIRS_PER_CAPTURE = {"original": 6, "profile": 6, "a": 8, "b": 8}
TIMING_COLUMNS = [
    "capture", "pair", "slot", "backend", "position", "stage", "iterations", "cpu_ns", "elapsed_ns",
]
ALLOCATION_COLUMNS = [
    "build", "stage", "peer", "iterations", "requests", "requested_bytes", "frees",
]


def backend_order(capture, pair):
    backends = ("base", "peer", "candidate") if capture in ("a", "b") else ("base", "peer")
    if capture == "b":
        backends = tuple(reversed(backends))
    return backends if pair % 2 == 0 else tuple(reversed(backends))


def original_stage_order(pair):
    warm_stages = ORIGINAL_WARM_ORDERS[pair]
    if pair % 2 == 0:
        return ("first-pool", *warm_stages)
    return (*warm_stages, "first-pool")


def load_timings(folder):
    timings = {}
    with (folder / "timings.csv").open() as timing_file:
        for row in csv.DictReader(timing_file):
            capture = row["capture"]
            pair = int(row["pair"])
            position = int(row["position"])
            stage = row["stage"]
            iterations = int(row["iterations"])

            assert capture in PAIRS_PER_CAPTURE and pair in range(PAIRS_PER_CAPTURE[capture])
            assert backend_order(capture, pair)[int(row["slot"])] == row["backend"]
            if capture == "original":
                assert stage == original_stage_order(pair)[position]
                assert iterations == ORIGINAL_ITERATIONS[stage] and row["cpu_ns"] == ""
            else:
                assert stage == PROFILE_STAGES[(position + pair) % len(PROFILE_STAGES)]
                assert iterations == PROFILE_ITERATIONS[stage] and int(row["cpu_ns"]) > 0

            key = (capture, row["backend"], stage, pair)
            assert key not in timings and int(row["elapsed_ns"]) > 0
            timings[key] = {
                "cpu": float(row["cpu_ns"] or 0) / iterations,
                "wall": int(row["elapsed_ns"]) / iterations,
            }
    assert len(timings) == 648
    return timings


def samples(timings, capture, backend, stage, clock):
    return [
        timings[capture, backend, stage, pair][clock]
        for pair in range(PAIRS_PER_CAPTURE[capture])
    ]


def report_timings(timings):
    for stage in ORIGINAL_ITERATIONS:
        native = samples(timings, "original", "base", stage, "wall")
        peer = samples(timings, "original", "peer", stage, "wall")
        paired_ratio = median(left / right for left, right in zip(native, peer))
        print(
            f"original {stage:12} wall ns/op native {median(native):.2f} "
            f"peer {median(peer):.2f} paired native/peer {paired_ratio:.3f}"
        )

    for capture in ("profile", "a", "b"):
        for stage in PROFILE_STAGES:
            for clock in ("cpu", "wall"):
                baseline = samples(timings, capture, "base", stage, clock)
                peer = samples(timings, capture, "peer", stage, clock)
                summary = f"base={median(baseline):.2f} peer={median(peer):.2f}"
                if capture != "profile":
                    candidate = samples(timings, capture, "candidate", stage, clock)
                    change = median(
                        100 * (new / old - 1) for old, new in zip(baseline, candidate)
                    )
                    wins = sum(new < old for old, new in zip(baseline, candidate))
                    peer_ratio = median(new / other for other, new in zip(peer, candidate))
                    summary += (
                        f" candidate={median(candidate):.2f} change={change:+.2f}% "
                        f"wins={wins}/8 candidate/peer={peer_ratio:.3f}"
                    )
                print(capture, stage, clock, summary)


def report_allocations(folder):
    counts = {}
    with (folder / "allocations.csv").open() as allocation_file:
        for row in csv.DictReader(allocation_file):
            iterations = int(row["iterations"])
            key = (row["build"], row["stage"], row["peer"], iterations)
            totals = tuple(int(row[field]) for field in ("requests", "requested_bytes", "frees"))
            assert key not in counts and all(total % iterations == 0 for total in totals)
            counts[key] = tuple(total // iterations for total in totals)

    assert len(counts) == 80
    for stage in PROFILE_STAGES:
        for peer in ("native", "peer"):
            expected = counts["base", stage, peer, 256]
            for build in ("base", "candidate"):
                for batch_size in (256, 512):
                    assert counts[build, stage, peer, batch_size] == expected
            print("heap", stage, peer, "requests/bytes/frees", *expected)


def analyze(folder):
    report_timings(load_timings(folder))
    report_allocations(folder)


def check_hash(path, expected):
    assert hashlib.sha256(path.read_bytes()).hexdigest() == expected, path


def unpack_baseline(repo, source):
    source.mkdir()
    command = ["git", "-C", repo, "archive", BASELINE_COMMIT, *SOURCE_PATHS]
    with subprocess.Popen(command, stdout=subprocess.PIPE) as archive:
        with tarfile.open(fileobj=archive.stdout, mode="r|") as files:
            files.extractall(source, filter="data")
        assert archive.wait() == 0


def prepare_consumer(repo, probe):
    rust_sources = probe / "src"
    rust_sources.mkdir(parents=True)
    manifest = (ORIGINAL_BENCHMARK / "consumer.toml").read_text()
    manifest = manifest.replace('path = "pbrs-0.2.4"', 'path = "../source"')
    (probe / "Cargo.toml").write_text(
        manifest + '[features]\nmeasure-alloc=[]\n[[bin]]\n'
        'name="reflection-profile"\npath="src/profile.rs"\n'
    )
    shutil.copy(ORIGINAL_BENCHMARK / "consumer.lock", probe / "Cargo.lock")

    original = ORIGINAL_BENCHMARK / "src/main.rs"
    shutil.copy(original, rust_sources / "main.rs")
    verification_code = original.read_text().split("fn measure(")[0].replace(
        "use std::{hint::black_box, sync::Arc, time::Instant};",
        'use std::{hint::black_box, sync::Arc};\n'
        '#[cfg(not(feature="measure-alloc"))] use std::time::Instant;',
    )
    operations = (EVIDENCE / "operations.rs").read_text()
    (rust_sources / "profile.rs").write_text(verification_code + operations)
    shutil.copy(EVIDENCE / "alloc_counts.rs", rust_sources / "alloc_counts.rs")

    proto = probe / "person.proto"
    schema_version = f"{BASELINE_COMMIT}:proto/person.proto"
    proto.write_bytes(subprocess.check_output(["git", "-C", repo, "show", schema_version]))
    descriptor = probe / "person.fds"
    subprocess.run(["protoc", "-I", probe, f"--descriptor_set_out={descriptor}", proto], check=True)
    check_hash(descriptor, DESCRIPTOR_SHA256)
    check_hash(EVIDENCE / "borrowed-context.patch", PROTOTYPE_SHA256)
    return descriptor


def apply_prototype(source):
    patch = EVIDENCE / "borrowed-context.patch"
    # The archived source is its own patch root even inside a larger checkout.
    env = {**os.environ, "GIT_CEILING_DIRECTORIES": str(source.parent.resolve())}
    subprocess.run(["git", "apply", "--unidiff-zero", patch], cwd=source, env=env, check=True)
    for name, expected_hash in PATCHED_SOURCES.items():
        check_hash(source / name, expected_hash)


def build_binary(probe, target, name, destination, *options):
    subprocess.run(
        ["cargo", "+1.100.0", "build", "--release", "--locked", "--bin", name, *options],
        cwd=probe, env={**os.environ, "CARGO_TARGET_DIR": str(target)}, check=True,
    )
    shutil.copy(target / "release" / name, destination)


def verify_consumers(work, descriptor):
    probe = work / "probe"
    target = Path(os.environ.get("CARGO_TARGET_DIR", work / "target")).resolve()
    build_binary(probe, target, "reflection-screen", work / "original")
    subprocess.run([work / "original", descriptor, "both", "verify"], check=True)

    with (work / "allocations.csv").open("x", newline="") as allocation_file:
        writer = csv.writer(allocation_file, lineterminator="\n")
        writer.writerow(ALLOCATION_COLUMNS)
        for build in ("base", "candidate"):
            if build == "candidate":
                apply_prototype(work / "source")
            timed = work / f"{build}-time"
            counted = work / f"{build}-counts"
            build_binary(probe, target, "reflection-profile", timed)
            build_binary(
                probe, target, "reflection-profile", counted, "--features", "measure-alloc",
            )
            subprocess.run([timed, descriptor, "verify"], check=True)
            output = subprocess.check_output([counted, descriptor], text=True)
            rows = csv.reader(io.StringIO(output))
            assert next(rows) == ALLOCATION_COLUMNS[1:]
            writer.writerows([build, *row] for row in rows)


def record_original(writer, work, descriptor, cpu):
    output = subprocess.check_output(
        [
            "taskset", "-c", cpu, sys.executable, ORIGINAL_BENCHMARK / "run.py",
            work / "original", descriptor,
        ],
        text=True,
    )
    for row in csv.DictReader(io.StringIO(output)):
        pair = int(row["block"]) - 1
        backend = "base" if row["peer"] == "pbrs" else "peer"
        slot = backend_order("original", pair).index(backend)
        writer.writerow([
            "original", pair, slot, backend, int(row["position"]) - 1,
            row["operation"], row["iterations"], "", row["elapsed_ns"],
        ])


def record_timings(work, descriptor, cpu):
    with (work / "timings.csv").open("x", newline="") as timing_file:
        writer = csv.writer(timing_file, lineterminator="\n")
        writer.writerow(TIMING_COLUMNS)
        record_original(writer, work, descriptor, cpu)
        for capture in ("profile", "a", "b"):
            for pair in range(PAIRS_PER_CAPTURE[capture]):
                for slot, backend in enumerate(backend_order(capture, pair)):
                    binary_name = "candidate-time" if backend == "candidate" else "base-time"
                    implementation = "peer" if backend == "peer" else "native"
                    command = [
                        "taskset", "-c", cpu, work / binary_name,
                        descriptor, implementation, str(pair),
                    ]
                    output = subprocess.check_output(command, text=True)
                    rows = csv.reader(io.StringIO(output))
                    writer.writerows([capture, pair, slot, backend, *row] for row in rows)


def replay(repo, work, mode, cpu):
    work.mkdir(exist_ok=True)
    unpack_baseline(repo, work / "source")
    descriptor = prepare_consumer(repo, work / "probe")
    if mode == "prepare":
        return
    verify_consumers(work, descriptor)
    if mode == "verify":
        recorded_allocations = (EVIDENCE / "allocations.csv").read_bytes()
        assert (work / "allocations.csv").read_bytes() == recorded_allocations
        return
    record_timings(work, descriptor, cpu)
    analyze(work)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path)
    parser.add_argument("--work", type=Path)
    parser.add_argument("--mode", choices=["prepare", "verify", "time"], default="verify")
    parser.add_argument("--cpu", default="4")
    args = parser.parse_args()
    if args.work is None:
        analyze(EVIDENCE)
    else:
        replay(args.repo.resolve(), args.work.resolve(), args.mode, args.cpu)


if __name__ == "__main__":
    main()
