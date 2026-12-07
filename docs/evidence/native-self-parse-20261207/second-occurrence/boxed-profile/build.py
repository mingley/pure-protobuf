#!/usr/bin/env python3
"""Rebuild both shipping field layouts and their pinned peer from a clean source archive."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
SELF_PARSE = HERE.parents[1]
sys.path.insert(0, str(SELF_PARSE))
from prepare import CARGO, SOURCES, build_consumer, checked, generate

BASE = "ed631498399144cceff581e0c3112f9faa493771"
BINDINGS = {
    "base": "c231d4e4139fe0e3446db992596af43352ebb003acd91ba7810c1041c51a1ef3",
    "boxed": "5c8d0ab82c00a878ce81635e4b70f1c80d4b505cfbc36f765b71999af142e1dc",
    "candidate": "632c4ae048d9cfe34bc1b0c6575a912a8c20ac7a9be7c4d4c96f1c62add04e67",
}
PROFILER = "86e3a85976fdc9dc8449bba923a269fa97a5c6cd9946f594f1135fc9d6e28a74"
STAGE_DRIVER = "92f0f7ee102c38d2fface61bec13e05fdcfd2dcd19622316d44413e139bebbec"


def check_digest(path, expected):
    observed = hashlib.sha256(path.read_bytes()).hexdigest()
    if observed != expected:
        raise ValueError(f"{path} has SHA-256 {observed}, expected {expected}")


def extract_source(repo, work):
    source = work / "source"
    source.mkdir()
    with tempfile.TemporaryFile(dir=work) as output:
        checked("git", "-C", repo, "archive", BASE, *SOURCES, "tests/proof/codegen_parity", stdout=output)
        output.seek(0)
        with tarfile.open(fileobj=output, mode="r|") as archive:
            archive.extractall(source, filter="data")
    return source


def prepare_profiles(work, source, env):
    generate(source, work, "base", env)
    output = work / "inputs/boxed"
    output.mkdir()
    plugin = Path(env["CARGO_TARGET_DIR"]) / "debug/protoc-gen-pbrs"
    checked(env.get("PROTOC", "protoc"), "-I", source / "proto", f"--plugin=protoc-gen-pbrs={plugin}",
            "--pbrs_opt=boxed=.cases.Node.child", f"--pbrs_out={output}", source / "proto/codec_cases.proto",
            cwd=source, env=env)
    for variant in ("base", "boxed"):
        check_digest(work / "inputs" / variant / "codec_cases.rs", BINDINGS[variant])

    probe = work / "probe"
    shutil.copytree(SELF_PARSE / "probe", probe)
    common = (source / "tests/proof/codec_benchmark/src/main.rs").read_text()
    common_start = common.index('#[cfg(feature = "allocations")]')
    common_end = common.index("// Canonicalize repeated map entries")
    (probe / "src/common.rs").write_text(common[common_start:common_end])
    check_digest(HERE / "consumer.rs", PROFILER)
    shutil.copyfile(HERE / "consumer.rs", probe / "examples/boxed_compare.rs")
    shutil.copyfile(work / "inputs/base/codec_cases.rs", probe / "src/codec_cases.rs")
    return probe


def build_profiles(work, probe, env):
    package_binary = Path(env["CARGO_TARGET_DIR"]) / "release/examples/boxed_compare"
    for suffix, flags in (("time", ()), ("counts", ("--features", "allocations"))):
        checked(*CARGO, "build", "--release", "--locked", "--offline", "--example", "boxed_compare",
                *flags, cwd=probe, env=env)
        saved = work / f"bin/boxed-compare-{suffix}"
        shutil.copy2(package_binary, saved)
        checked(saved, "verify")


def build_rejected(work, source, probe, env):
    evidence = HERE.parent / "fused-merge"
    checked("git", "apply", "--no-index", HERE.parent / "driver.patch", cwd=probe)
    checked("rustfmt", "+1.100.0", "--edition", "2024", "--config", "skip_children=true", probe / "src/main.rs")
    check_digest(probe / "src/main.rs", STAGE_DRIVER)
    shutil.copyfile(evidence / "ownership.rs", probe / "examples/ownership.rs")
    for variant in ("base", "candidate"):
        if variant == "candidate":
            checked("git", "apply", "--no-index", evidence / "experiment.patch", cwd=source)
            generate(source, work, "candidate", env)
            generated = work / "inputs/candidate/codec_cases.rs"
            check_digest(generated, BINDINGS[variant])
            shutil.copyfile(generated, probe / "src/codec_cases.rs")
        for suffix in ("time", "counts"):
            build_consumer(probe, "pbrs-child-window-proof", work / f"bin/{variant}-{suffix}",
                           env, counted=suffix == "counts")
    checked(*CARGO, "run", "--locked", "--offline", "--release", "--example", "backing", "--", "final",
            cwd=probe, env=env)
    checked(*CARGO, "run", "--locked", "--offline", "--release", "--example", "ownership", cwd=probe, env=env)
    checked(*CARGO, "run", "--locked", "--offline", "--manifest-path",
            source / "tests/proof/validated_lazy/Cargo.toml", cwd=source, env=env)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="empty scratch directory")
    parser.add_argument("--repo", type=Path, default=Path.cwd())
    parser.add_argument("--target-dir", type=Path, help="optional warm Cargo target directory")
    parser.add_argument("--also-rejected", action="store_true", help="also build the archived fused-merge experiment")
    parser.add_argument("--inputs-only", action="store_true", help="regenerate and check the two shipping profiles")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    if any(work.iterdir()):
        parser.error("scratch directory must start empty")
    source = extract_source(args.repo.resolve(), work)
    for child in ("tmp", "bin"):
        (work / child).mkdir()
    target = args.target_dir.resolve() if args.target_dir else work / "target"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), TMPDIR=str(work / "tmp"), CARGO_INCREMENTAL="0",
               CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_TEST_DEBUG="0")
    env.setdefault("CARGO_BUILD_JOBS", "1")
    compiler = subprocess.check_output([env.get("PROTOC", "protoc"), "--version"], text=True).strip()
    if compiler != "libprotoc 35.1":
        parser.error(f"expected protoc 35.1, found {compiler}")
    probe = prepare_profiles(work, source, env)
    if args.inputs_only:
        return
    build_profiles(work, probe, env)
    shutil.copyfile(HERE / "distinct_backing.rs", probe / "examples/profile_backing.rs")
    checked(*CARGO, "run", "--release", "--locked", "--offline", "--example", "profile_backing",
            cwd=probe, env=env)
    for binary in ("pbrs_boxed", "pbrs_boxed_default"):
        checked(*CARGO, "run", "--locked", "--offline", "--manifest-path",
                source / "tests/proof/codegen_parity/Cargo.toml", "--bin", binary, cwd=source, env=env)
    if args.also_rejected:
        build_rejected(work, source, probe, env)


if __name__ == "__main__":
    main()
