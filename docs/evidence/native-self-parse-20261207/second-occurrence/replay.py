#!/usr/bin/env python3
"""Rebuild and compare the single exclusive-memo change using the parent evidence harness."""
import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PARENT = HERE.parent
sys.path.insert(0, str(PARENT))
from prepare import CARGO, SOURCES, build_consumer, checked, generate

BASE = "84a79e840bca6f58665ed1d275e9dd1063036c75"
BASE_RUNTIME = "50f73f08a5240843b88e0c4c74b69b5896c45c1258cc359d90c38a577029c620"
NEW_RUNTIME = "e60401a198ad7084eee7e357e34a41690be7f5d3a9e3e331386175423226a0fc"
DRIVER = "92f0f7ee102c38d2fface61bec13e05fdcfd2dcd19622316d44413e139bebbec"
BINDING = "c231d4e4139fe0e3446db992596af43352ebb003acd91ba7810c1041c51a1ef3"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def substitute(text, old, new):
    assert text.count(old) == 1, old
    return text.replace(old, new)


def create_layout(work, probe):
    # Cargo needs distinct package IDs to link two copies in one binary.
    shadow = work / "shadow"
    shutil.copytree(work / "source", shadow)
    manifest = shadow / "Cargo.toml"
    text = manifest.read_text()
    manifest.write_text(text.replace('version = "0.2.4"', 'version = "0.2.4-local-shadow"', 1))
    cross = work / "cross"
    (cross / "src").mkdir(parents=True)
    (cross / "Cargo.toml").write_text('''[package]
name = "duplicate-child-layout-control"
version = "0.0.0"
edition = "2024"
publish = false
[workspace]
members = ["left", "right"]
resolver = "2"
[dependencies]
left = { path = "left" }
right = { path = "right" }
[profile.release]
lto = "thin"
codegen-units = 1
''')
    (cross / "src/main.rs").write_text('''fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 1 {
        left::run();
        right::run();
    } else if args[1] == "prost" || args[3] == "left" {
        left::run();
    } else {
        right::run();
    }
}
''')
    for name, runtime in (("left", "source"), ("right", "shadow")):
        facade = cross / name
        shutil.copytree(probe / "src", facade / "src")
        (facade / "src/main.rs").unlink()
        program = (probe / "src/main.rs").read_text()
        (facade / "src/lib.rs").write_text(substitute(program, "fn main() {", "pub fn run() {"))
        toml = (probe / "Cargo.toml").read_text().split("[profile.release]")[0]
        toml = toml.replace("[workspace]\n", "").replace("pbrs-child-window-proof", name)
        (facade / "Cargo.toml").write_text(toml.replace('path = "../source"', f'path = "../../{runtime}"'))
        build = (probe / "build.rs").read_text().replace("../source/proto", "../../source/proto")
        (facade / "build.rs").write_text(build)
    return cross


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path)
    parser.add_argument("--repo", default=Path.cwd(), type=Path)
    parser.add_argument("--cpu", default=4, type=int)
    parser.add_argument("--build-only", action="store_true")
    parser.add_argument("--verify-inputs", action="store_true", help="check emitted Rust, consumer and runtime source hashes")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(exist_ok=True, parents=True)
    if any(work.iterdir()):
        parser.error("scratch directory must start empty")
    source = work / "source"
    source.mkdir()
    with tempfile.TemporaryFile(dir=work) as stream:
        checked("git", "-C", args.repo.resolve(), "archive", BASE, *SOURCES, stdout=stream)
        stream.seek(0)
        with tarfile.open(fileobj=stream, mode="r|") as archive:
            archive.extractall(source, filter="data")
    (work / "tmp").mkdir()
    env = dict(os.environ, CARGO_TARGET_DIR=str(work / "target"), TMPDIR=str(work / "tmp"),
               CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_TEST_DEBUG="0")
    env.setdefault("CARGO_BUILD_JOBS", "2")
    compiler = subprocess.check_output([env.get("PROTOC", "protoc"), "--version"], text=True).strip()
    assert compiler == "libprotoc 35.1", compiler
    generate(source, work, "base", env)
    probe = work / "probe"
    shutil.copytree(PARENT / "probe", probe)
    checked("git", "apply", "--no-index", HERE / "driver.patch", cwd=probe)
    checked("rustfmt", "+1.100.0", "--edition", "2024", "--config", "skip_children=true", probe / "src/main.rs")
    assert digest((probe / "src/main.rs").read_bytes()) == DRIVER
    common = (source / "tests/proof/codec_benchmark/src/main.rs").read_text()
    lower = common.index('#[cfg(feature = "allocations")]')
    (probe / "src/common.rs").write_text(common[lower:common.index("// Canonicalize repeated map entries")])
    generated = work / "inputs/base/codec_cases.rs"
    assert digest(generated.read_bytes()) == BINDING
    shutil.copyfile(generated, probe / "src/codec_cases.rs")
    cross = create_layout(work, probe)
    baseline = (source / "src/lazy.rs").read_bytes()
    assert digest(baseline) == BASE_RUNTIME
    old = b"            let _ = inner.parsed.set(m);"
    new = b"            inner.parsed = crate::rt::MemoCell::from(m);"
    assert baseline.count(old) == 1
    candidate = baseline.replace(old, new)
    assert digest(candidate) == NEW_RUNTIME
    if args.verify_inputs:
        print("Generated binding, measured driver and both runtime implementations verified.")
        return
    binary = work / "bin"
    binary.mkdir()
    for variant, code in (("base", baseline), ("final", candidate)):
        (source / "src/lazy.rs").write_bytes(code)
        for kind in ("time", "counts"):
            build_consumer(probe, "pbrs-child-window-proof", binary / f"{variant}-{kind}", env,
                           counted=kind == "counts")
    checked(*CARGO, "run", "--locked", "--offline", "--manifest-path",
            source / "tests/proof/validated_lazy/Cargo.toml", cwd=source, env=env)
    checked(*CARGO, "run", "--release", "--locked", "--offline", "--example", "backing", "--", "final",
            cwd=probe, env=env)
    checked(*CARGO, "generate-lockfile", "--offline", cwd=cross, env=env)
    for layout, left, right in (("swapped", candidate, baseline), ("ordered", baseline, candidate)):
        (source / "src/lazy.rs").write_bytes(left)
        (work / "shadow/src/lazy.rs").write_bytes(right)
        build_consumer(cross, "duplicate-child-layout-control", binary / f"final-{layout}", env)
    if not args.build_only:
        code = (PARENT / "capture.py").read_text()
        code = substitute(code, "len(lines) == 22", "len(lines) == 30")
        code = substitute(code, '"other" if other else "native"', '"right" if other else "left"')
        script = work / "capture.py"
        script.write_text(code)
        checked(sys.executable, script, work, "--cpu", str(args.cpu), "--output", work / "observations.tsv.gz")


if __name__ == "__main__":
    main()
