#!/usr/bin/env python3
"""Reconstruct and verify the exact measured Rust sources. Optional Linux builds use Cargo or the original rustc inputs."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

PACKET = Path(__file__).resolve().parent
PROVENANCE = json.loads((PACKET / "provenance.json").read_text())
VERSIONS = PROVENANCE["versions"]
ORDER = ("baseline", "guarded", "packed", "alwayspacked", "forced")
MODULE = "pbrs-grpc/src/service_config.rs"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def run(cmd, *, cwd=None, env=None, capture=False):
    return subprocess.run(cmd, cwd=cwd, env=env, check=True,
                          stdout=subprocess.PIPE if capture else None).stdout


def verified_source(repo, work, stage):
    content = run(["git", "-C", repo, "show", f"{VERSIONS['baseline']['git_ref']}:{MODULE}"], capture=True)
    with tempfile.TemporaryDirectory(dir=work) as temp:
        source = Path(temp) / "service_config.rs"
        for index, name in enumerate(ORDER[:ORDER.index(stage) + 1]):
            if index == 0:
                source.write_bytes(content)
            else:
                with gzip.open(PACKET / "patches" / (name + ".patch.gz"), "rb") as patch:
                    subprocess.run(["patch", "--silent", "--batch", "--fuzz=0", "-p1"],
                                   input=patch.read(), cwd=temp, check=True)
            content = source.read_bytes()
            if sha(content) != VERSIONS[name]["module_sha256"]:
                raise ValueError(f"source hash mismatch for {name}")
    return content


def exact_rustc(args, out):
    externs = PROVENANCE["dependency_rlibs"]
    cmd = [args.rustc, "--edition=2024", "--crate-name", "retry_bucket_probe", "-C", "opt-level=3",
           "-C", "codegen-units=1", "-C", "debuginfo=0", "-C", "strip=symbols", "main.rs", "-o", "probe"]
    for crate, item in externs.items():
        matches = list(args.rlib_cache.glob("*/*/out/" + item["file"]))
        if len(matches) != 1 or sha(matches[0].read_bytes()) != item["sha256"]:
            raise ValueError(f"exact cached artifact unavailable for {crate}")
        cmd.extend(["--extern", f"{crate}={matches[0]}"])
    for directory in sorted(args.rlib_cache.glob("*/*/out")):
        cmd.extend(["-L", f"dependency={directory}"])
        if any(directory.glob("*.a")):
            cmd.extend(["-L", f"native={directory}"])
    run(cmd, cwd=out, env=dict(os.environ, TMPDIR=str(out)))


def cargo_build(args, out):
    # Keep public status types identical for every stage. They are supplied by
    # this checkout, while the measured throttle comes from verified_source().
    types = args.types_tree or args.repo
    manifest = f'''[package]
name = "retry_bucket_probe"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]

[[bin]]
name = "probe"
path = "main.rs"

[dependencies]
pbrs-grpc = {{ path = {json.dumps(str(types / "pbrs-grpc"))}, default-features = false, features = ["prost"] }}
tokio = {{ version = "=1.53.1", features = ["rt", "sync"] }}
serde_json = {{ version = "=1.0.151", features = ["arbitrary_precision"] }}
http = "=1.5.0"
libc = "=0.2.189"

[profile.release]
opt-level = 3
codegen-units = 1
debug = 0
strip = "symbols"
'''
    (out / 'Cargo.toml').write_text(manifest)
    shutil.copyfile(PACKET / "Cargo.lock", out / 'Cargo.lock')
    if args.mode == "cargo-prepare":
        return
    target = args.work / "cargo-target"
    cmd = [args.cargo, "build", "--locked", "--release", "--target-dir", target]
    if args.offline:
        cmd.append("--offline")
    run(cmd, cwd=out)
    shutil.copy2(target / "release" / "probe", out / "probe")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--repo", type=Path, required=True)
    p.add_argument("--work", type=Path, required=True)
    p.add_argument("--mode", choices=["prepare", "cached-rustc", "cargo", "cargo-prepare"], default="prepare")
    p.add_argument("--rlib-cache", type=Path)
    p.add_argument("--types-tree", type=Path)
    p.add_argument("--rustc", default="rustc")
    p.add_argument("--cargo", default="cargo")
    p.add_argument("--offline", action="store_true")
    p.add_argument("stages", choices=ORDER, nargs="+")
    args = p.parse_args()
    args.repo, args.work = args.repo.resolve(), args.work.resolve()
    args.work.mkdir(parents=True, exist_ok=True)
    if args.types_tree:
        args.types_tree = args.types_tree.resolve()
    if args.rlib_cache:
        args.rlib_cache = args.rlib_cache.resolve()
    if args.mode == "cached-rustc" and not args.rlib_cache:
        p.error("--rlib-cache is required with cached-rustc")
    if sha((PACKET / "main.rs").read_bytes()) != PROVENANCE["main_sha256"]:
        raise ValueError("benchmark source hash mismatch")
    for stage in args.stages:
        out = args.work / "build" / stage
        out.mkdir(parents=True, exist_ok=True)
        module = verified_source(args.repo, args.work, stage)
        (out / "service_config.rs").write_bytes(module)
        shutil.copyfile(PACKET / "main.rs", out / "main.rs")
        if args.mode == "cached-rustc":
            exact_rustc(args, out)
        elif args.mode in ("cargo", "cargo-prepare"):
            cargo_build(args, out)
            if args.mode == "cargo-prepare":
                print(stage, sha(module), out / "Cargo.toml")
                continue
        else:
            print(stage, sha(module))
            continue
        result = {"stage": stage, "module_sha256": sha(module), "binary_sha256": sha((out / "probe").read_bytes()),
                  "build": args.mode}
        (out / "build.json").write_text(json.dumps(result, indent=2) + "\n")
        print(stage, result["module_sha256"], result["binary_sha256"])


if __name__ == "__main__":
    main()
