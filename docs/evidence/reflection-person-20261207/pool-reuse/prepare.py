"""Build the locked repeated-parse consumer and verify both source revisions."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent


def source_bytes(repo, candidate, metadata):
    if candidate:
        return candidate.read_bytes()
    live = (repo / "src/dynamic.rs").read_bytes()
    if hashlib.sha256(live).hexdigest() == metadata["candidate_dynamic_rs_sha256"]:
        return live
    return subprocess.check_output(["git", "-C", repo, "cat-file", "blob", metadata["candidate_dynamic_rs_blob"]])


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--repo", type=Path, required=True)
    cli.add_argument("--work", type=Path, required=True)
    cli.add_argument("--candidate-source", type=Path, help="matching src/dynamic.rs for a pre-commit replay")
    cli.add_argument("--google-include", type=Path, help="protoc 35.1 include directory")
    args = cli.parse_args()
    repo, work = args.repo.resolve(), args.work.resolve()
    if work.exists() and any(work.iterdir()):
        cli.error("--work must be empty")
    work.mkdir(parents=True, exist_ok=True)
    metadata = json.loads((HERE / "metadata.json").read_text())
    original = repo / "docs/evidence/reflection-person-20261207/parse-cost/replay.py"
    spec = importlib.util.spec_from_file_location("reflection_profile", original)
    profile = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(profile)
    profile.BASELINE_COMMIT = metadata["base"]
    source, probe = work / "source", work / "probe"
    profile.unpack_baseline(repo, source)
    dynamic = source / "src/dynamic.rs"
    profile.check_hash(dynamic, metadata["base_dynamic_rs_sha256"])
    profile.prepare_consumer(repo, probe)
    manifest = probe / "Cargo.toml"
    contents = manifest.read_text()
    assert contents.count('prost = "=0.14.4"') == 1
    manifest.write_text(contents.replace('prost = "=0.14.4"', 'prost = "=0.14.6"'))
    shutil.copy(HERE / "consumer.lock", probe / "Cargo.lock")
    profile.check_hash(probe / "Cargo.lock", metadata["locked_consumer_sha256"])
    sources = probe / "examples"
    (sources / "support").mkdir(parents=True)
    for name in ("pool_paths.rs", "snapshot.rs"):
        shutil.copy(HERE / name, sources / name)
    shutil.copy(HERE / "meter.rs", sources / "support/meter.rs")
    shapes = "docs/evidence/reflection-person-20261207/field-lookup-empty/sources/shapes.proto"
    (probe / "shapes.proto").write_bytes(subprocess.check_output(["git", "-C", repo, "show", f"{metadata['base']}:{shapes}"]))
    includes = args.google_include or Path(shutil.which("protoc")).resolve().parent.parent / "include"
    descriptor = probe / "check.fds"
    subprocess.run(["protoc", "-I", probe, "-I", includes, f"--descriptor_set_out={descriptor}",
                    "person.proto", "shapes.proto", "google/protobuf/empty.proto"], check=True)
    profile.check_hash(descriptor, metadata["descriptor_sha256"])
    raw, binaries = work / "raw", work / "bin"
    raw.mkdir()
    binaries.mkdir()
    target = Path(os.environ.get("CARGO_TARGET_DIR", work / "target")).resolve()
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_INCREMENTAL="0")
    cargo = ["cargo", "+1.100.0", "build", "--release", "--locked", "--offline", "--example", "pool_paths"]
    snapshots = []
    for build in ("base", "candidate"):
        if build == "candidate":
            dynamic.write_bytes(source_bytes(repo, args.candidate_source, metadata))
            profile.check_hash(dynamic, metadata["candidate_dynamic_rs_sha256"])
        subprocess.run(cargo + ["--example", "snapshot"], env=env, cwd=probe, check=True)
        binary = binaries / build
        shutil.copy2(target / "release/examples/pool_paths", binary)
        subprocess.run([binary, descriptor, "verify"], check=True)
        snapshots.append(subprocess.check_output([target / "release/examples/snapshot", descriptor]))
        subprocess.run(cargo + ["--features", "measure-alloc"], env=env, cwd=probe, check=True)
        with (raw / f"{build}-alloc.csv").open("wb") as stream:
            subprocess.run([target / "release/examples/pool_paths", descriptor], stdout=stream, check=True)
    assert snapshots[0] == snapshots[1]
    (raw / "snapshot-alloc.csv").write_bytes(snapshots[0])
    print(f"Verified both source revisions; wrote independent allocation records to {raw}")


if __name__ == "__main__":
    main()
