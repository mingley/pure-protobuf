#!/usr/bin/env python3
"""Build the frozen consumer in scratch, regenerate the baseline/final parsers and verify their hashes."""
import argparse
import hashlib
import json
import os
import shutil
import subprocess
import tarfile
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PINS = json.loads((HERE / "environment.json").read_text())
SOURCES = ("Cargo.toml", "Cargo.lock", "README.md", "build.rs", "rustfmt.toml", "clippy.toml",
           "src", "vendor/google", "examples", "pbrs-grpc", "protobuf-tonic", "proto/codec_cases.proto",
           "tests/proof/codec_benchmark/src/main.rs", "tests/proof/validated_lazy")
CARGO = ("cargo", "+1.100.0")


def checked(*arguments, cwd=None, env=None, **options):
    return subprocess.run(arguments, cwd=cwd, env=env, check=True, **options)


def snapshot(repo, source):
    source.mkdir()
    with tempfile.TemporaryFile(dir=source.parent) as stream:
        checked("git", "-C", repo, "archive", PINS["source"], *SOURCES, stdout=stream)
        stream.seek(0)
        with tarfile.open(fileobj=stream, mode="r|") as archive:
            archive.extractall(source, filter="data")
    checked("git", "init", "-q", cwd=source)


def generate(source, work, name, env):
    output = work / "inputs" / name
    output.mkdir(parents=True)
    checked(*CARGO, "build", "--locked", "--offline", "-p", "pbrs", "--no-default-features",
            "--features", "codegen", "--bin", "protoc-gen-pbrs", cwd=source, env=env)
    plugin = Path(env["CARGO_TARGET_DIR"]) / "debug/protoc-gen-pbrs"
    checked(env.get("PROTOC", "protoc"), "-I", source / "proto",
            f"--plugin=protoc-gen-pbrs={plugin}", f"--pbrs_out={output}",
            source / "proto/codec_cases.proto", cwd=source, env=env)


def verify_hashes(work, names):
    for name in names:
        path = work / "inputs" / name / "codec_cases.rs"
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        if digest != PINS["gen_sha256"][name]:
            raise ValueError(f"{name} generated source changed: {digest}")
        print(name, digest, flush=True)


def crossover_driver(probe, output):
    output.mkdir()
    (output / "src").mkdir()
    for name in ("Cargo.toml", "Cargo.lock", "build.rs", "src/common.rs"):
        content = (probe / name).read_text()
        (output / name).write_text(content.replace("pbrs-child-window-proof", "pbrs-child-window-crossover"))
    source = (probe / "src/main.rs").read_text()
    left = source.index("fn native_node(")
    right = source.index("fn peer_node(")
    other = source[left:right].replace("native_", "other_").replace("native::", "other::")
    source = source[:right] + other + source[right:]
    old = "#[allow(dead_code, clippy::all)]\nmod peer"
    both = '''#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod other {
    include!("other.rs");
}
#[allow(dead_code, clippy::all)]
mod peer'''
    assert source.count(old) == 1
    source = source.replace(old, both)
    old = """                } else {
                    case(&label, backend, mode, shared, iterations, wire, native_node, peer_node);"""
    alt = """                } else if backend == "pbrs" && args[3] == "other" {
                    case(&label, backend, mode, shared, iterations, wire, other_node, peer_node);
                } else {
                    case(&label, backend, mode, shared, iterations, wire, native_node, peer_node);"""
    assert source.count(old) == 1
    (output / "src/main.rs").write_text(source.replace(old, alt))


def build_consumer(crate, package, binary, env, counted=False):
    flags = ("--features", "allocations") if counted else ()
    checked(*CARGO, "build", "--locked", "--offline", "--release", *flags, cwd=crate, env=env)
    shutil.copyfile(Path(env["CARGO_TARGET_DIR"]) / "release" / package, binary)
    binary.chmod(0o755)
    checked(binary)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="new or empty scratch directory")
    parser.add_argument("--repo", type=Path, default=Path.cwd())
    parser.add_argument("--target-dir", type=Path, help="optional existing Cargo target cache")
    parser.add_argument("--all", action="store_true", help="also reconstruct the two retired prototypes")
    parser.add_argument("--verify-only", action="store_true", help="verify emitted bytes and semantic proof only")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    if any(work.iterdir()):
        parser.error(f"scratch must start empty: {work}")
    source = work / "source"
    snapshot(args.repo.resolve(), source)
    temp = work / "tmp"
    temp.mkdir()
    target = args.target_dir.resolve() if args.target_dir else work / "target"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), TMPDIR=str(temp), CARGO_INCREMENTAL="0",
               CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_TEST_DEBUG="0")
    env.setdefault("CARGO_BUILD_JOBS", "2")
    compiler = subprocess.check_output([env.get("PROTOC", "protoc"), "--version"], text=True).strip()
    if compiler != "libprotoc 35.1":
        parser.error(f"expected libprotoc 35.1; found {compiler}")
    # An archive retains commit timestamps. A warm Cargo target can otherwise
    # reuse a newer executable produced from a different local experiment.
    generator_env = dict(env, CARGO_TARGET_DIR=str(work / "generator-target"))
    generate(source, work, "base", generator_env)
    verify_hashes(work, ["base"])
    checked("git", "apply", HERE / "experiment.patch", cwd=source)
    generate(source, work, "final", generator_env)
    verify_hashes(work, ["final"])
    names = ["base", "final"]
    if args.all:
        for name in ("reuse", "transient"):
            inputs = work / "inputs" / name
            shutil.copytree(work / "inputs/base", inputs)
            checked("git", "apply", "--no-index", HERE / f"fixture-{name}.patch", cwd=inputs)
            names.append(name)
    verify_hashes(work, names)
    checked(*CARGO, "run", "--locked", "--offline", "--manifest-path",
            source / "tests/proof/validated_lazy/Cargo.toml", cwd=source, env=env)
    if args.verify_only:
        return
    probe = work / "probe"
    shutil.copytree(HERE / "probe", probe)
    common = (source / "tests/proof/codec_benchmark/src/main.rs").read_text()
    lower = common.index('#[cfg(feature = "allocations")]')
    upper = common.index("// Canonicalize repeated map entries")
    (probe / "src/common.rs").write_text(common[lower:upper])
    binaries = work / "bin"
    binaries.mkdir()
    cross = work / "crossover"
    crossover_driver(probe, cross)
    generated = {name: work / "inputs" / name / "codec_cases.rs" for name in names}
    for name in names:
        shutil.copyfile(generated[name], probe / "src/codec_cases.rs")
        checked(*CARGO, "run", "--locked", "--offline", "--release", "--example", "backing",
                "--", name, cwd=probe, env=env)
        for suffix in ("time", "counts"):
            build_consumer(probe, "pbrs-child-window-proof", binaries / f"{name}-{suffix}",
                           env, counted=suffix == "counts")
    for name in (item for item in names if item in ("final", "transient")):
        for layout in ("ordered", "swapped"):
            left, right = (generated["base"], generated[name])
            if layout == "swapped":
                left, right = right, left
            shutil.copyfile(left, cross / "src/codec_cases.rs")
            shutil.copyfile(right, cross / "src/other.rs")
            build_consumer(cross, "pbrs-child-window-crossover", binaries / f"{name}-{layout}", env)


if __name__ == "__main__":
    main()
