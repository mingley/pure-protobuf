"""Rebuild the peer-checked, locked reflection consumers in a new directory."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

sys.dont_write_bytecode = True
from shape_alloc import create as prepare_shape_counter
HERE = Path(__file__).resolve().parent
BASE = "6efb67c67a7bc32fb32e82a23a32b729a49d8b8f"


def checked(*command, cwd=None, env=None):
    subprocess.run(command, cwd=cwd, env=env, check=True)


def apply_patch(work, patch):
    with patch.open("rb") as stream:
        subprocess.run(["patch", "--quiet", "-p1"], cwd=work, stdin=stream, check=True)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--repo", required=True, type=Path)
    cli.add_argument("--work", required=True, type=Path)
    cli.add_argument("--study", choices=("dense-prefix", "shared-empty", "poolless-empty"), default="poolless-empty")
    cli.add_argument("--google-include", type=Path, help="protoc 35.1's include directory")
    args = cli.parse_args()
    repo, work = args.repo.resolve(), args.work.resolve()
    if work.exists() and any(work.iterdir()):
        cli.error("--work must be new or empty")
    work.mkdir(parents=True, exist_ok=True)
    old_profile = repo / "docs/evidence/reflection-person-20261207/parse-cost/replay.py"
    spec = importlib.util.spec_from_file_location("locked_profile", old_profile)
    profile = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(profile)
    profile.BASELINE_COMMIT = BASE
    source, probe = work / "source", work / "probe"
    metadata = json.loads((HERE / "environment.json").read_text())
    provenance = metadata["studies"][args.study]
    profile.unpack_baseline(repo, source)
    profile.check_hash(source / provenance["source"], provenance["baseline_sha256"])
    profile.prepare_consumer(repo, probe)
    examples = probe / "examples"
    examples.mkdir()
    study = work / args.study
    binaries, raw = study / "bin", study / "raw"
    binaries.mkdir(parents=True)
    raw.mkdir()
    for name in ("shapes.rs", "empty.rs"):
        shutil.copy(HERE / "sources" / name, examples / name)
        if args.study != "poolless-empty":
            apply_patch(examples, HERE / "sources" / f"earlier-{name[:-3]}.patch")
    prepare_shape_counter(HERE / "sources", probe)
    checked("protoc", "-I", HERE / "sources", f"--descriptor_set_out={work/'shapes.fds'}", HERE / "sources/shapes.proto")
    profile.check_hash(work / "shapes.fds", "b9307ae4315e99a0ebd51ddd0886d5eb844e5146f6e2a7ad35308c3aaa46d64d")
    google_include = args.google_include or Path(shutil.which("protoc")).resolve().parent.parent / "include"
    checked("protoc", "-I", google_include, f"--descriptor_set_out={study/'empty.fds'}", "google/protobuf/empty.proto")
    profile.check_hash(study / "empty.fds", "2e128cda32a47594857810e8bb8ed9616e34bbd3e301f42bf8fb1b424c332799")
    target = Path(os.environ.get("CARGO_TARGET_DIR", work / "target")).resolve()
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    cargo = ["cargo", "+1.100.0", "build", "--release", "--locked", "--offline"]
    for variant in ("base", "candidate"):
        if variant == "candidate":
            patch = HERE / "experiments" / args.study / "implementation.patch"
            profile.check_hash(patch, provenance["patch_sha256"])
            apply_patch(source, patch)
            profile.check_hash(source / provenance["source"], provenance["candidate_sha256"])
        checked(*cargo, "--bin", "reflection-profile", "--example", "empty", "--example", "shapes", cwd=probe, env=env)
        for suffix, program, descriptor in (
            ("", "reflection-profile", probe / "person.fds"),
            ("-shapes", "examples/shapes", work / "shapes.fds"),
            ("-empty", "examples/empty", study / "empty.fds"),
        ):
            binary = binaries / f"{variant}{suffix}"
            shutil.copy2(target / "release" / program, binary)
            checked(binary, descriptor, "verify")
        checked(*cargo, "--features", "measure-alloc", "--example", "empty", "--example", "shape_alloc", "--bin", "reflection-profile", cwd=probe, env=env)
        for suffix, program, descriptor in (
            ("", "reflection-profile", probe / "person.fds"),
            ("-empty", "examples/empty", study / "empty.fds"),
            ("-shapes", "examples/shape_alloc", work / "shapes.fds"),
        ):
            binary = target / "release" / program
            with (raw / f"{variant}{suffix}-alloc.csv").open("w") as output:
                subprocess.run([binary, descriptor, "count"], stdout=output, check=True)
    print(f"Verified both public consumers and wrote allocation measurements to {raw}")


if __name__ == "__main__":
    main()
