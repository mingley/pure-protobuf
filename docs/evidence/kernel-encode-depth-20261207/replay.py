#!/usr/bin/env python3
"""Replay encoder-depth controls against two pbrs trees and both Google peers."""
import argparse
import csv
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

sys.dont_write_bytecode = True
from wire import c_input

ROOT = Path(__file__).resolve().parent
GOOGLE_VERSION = "4.35.1-release"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def run(args, **kwargs):
    return subprocess.run(args, check=True, text=True, stdout=subprocess.PIPE, **kwargs).stdout


def only(matches, description):
    if len(matches) != 1:
        raise ValueError(f"expected exactly one {description}, found {len(matches)}: {matches}")
    return matches[0]


def build(package, binary):
    output = run(["cargo", "build", "--quiet", "-j1", "--message-format=json-render-diagnostics",
                  "--manifest-path", package / "Cargo.toml", "--bin", binary])
    messages = [json.loads(line) for line in output.splitlines()]
    executable = only([Path(m["executable"]) for m in messages
                       if m["reason"] == "compiler-artifact" and m["target"]["name"] == binary
                       and m["executable"]], f"built executable for {binary}")
    return executable, messages


def google_upb(package, messages):
    metadata = json.loads(run(["cargo", "metadata", "--locked", "--format-version=1",
                               "--manifest-path", package / "Cargo.toml"]))
    dep = only([p for p in metadata["packages"] if p["name"] == "protobuf"
                and p["version"] == GOOGLE_VERSION and p["source"] == CRATES_IO],
               f"crates.io protobuf {GOOGLE_VERSION} package")
    result = only([m for m in messages if m["reason"] == "build-script-executed"
                   and m["package_id"] == dep["id"]], f"build script for {dep['id']}")
    out_dir = Path(result["out_dir"])
    archive = out_dir / "liblibupb.a"
    if ("static=libupb" not in result["linked_libs"]
            or f"native={out_dir}" not in result["linked_paths"] or not archive.is_file()):
        raise ValueError(f"{dep['id']} did not link its expected archive {archive}")
    return Path(dep["manifest_path"]).parent / "libupb", archive


def c_compiler(source, target, include, archive):
    run([os.environ.get("CC", "cc"), "-O0", f"-I{include}", f"-I{include / 'third_party/utf8_range'}",
         source, archive, "-o", target])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, type=Path, help="stock pbrs crate")
    parser.add_argument("--candidate", required=True, type=Path, help="candidate pbrs crate")
    parser.add_argument("--output", required=True, type=Path, help="new replay directory")
    args = parser.parse_args()
    version = run(["protoc", "--version"]).strip()
    if version != "libprotoc 35.1":
        raise ValueError(f"requires libprotoc 35.1, found {version}")
    output = args.output.resolve()
    output.mkdir()
    os.environ.setdefault("CARGO_TARGET_DIR", str(output / "target"))
    generated = output / "generated"
    generated.mkdir()
    run(["protoc", f"-I{ROOT}", f"--rust_out={generated}", "--rust_opt=experimental-codegen=enabled,kernel=upb",
         ROOT / "depth.proto"])
    with (ROOT / "results.csv").open(newline="") as file:
        rows = list(csv.DictReader(file))
    if len(rows) != 126 or len({(r["mode"], r["leaf_shape"], r["layers"]) for r in rows}) != 126:
        raise ValueError("expected 126 unique cases")
    inputs = "".join(f"{r['mode']} {r['leaf_shape']} {r['layers']} {r['leaf_wire']}\n" for r in rows)
    direct_inputs = "".join(c_input(r["mode"], r["leaf_shape"], int(r["layers"]), r["leaf_wire"]) for r in rows)
    peers = {}
    for name, path in [("google", None), ("baseline", args.baseline), ("candidate", args.candidate)]:
        package = output / name
        shutil.copytree(generated, package / "src")
        shutil.copyfile(ROOT / "driver.rs", package / "src/main.rs")
        dependency = (json.dumps("=" + GOOGLE_VERSION) if path is None else
                      '{ package="pbrs",path=' + json.dumps(str(path.resolve())) + ' }')
        binary = "depth-" + name
        features = '["size-check"]' if name == "candidate" else '[]'
        (package / "Cargo.toml").write_text(
            f'[package]\nname="{binary}"\nversion="0.0.0"\nedition="2021"\n'
            f'[workspace]\n[dependencies]\nprotobuf={dependency}\n'
            f'[features]\ndefault={features}\nsize-check=[]\n')
        executable, messages = build(package, binary)
        peers[name] = (executable, inputs)
        if path is None:
            include, archive = google_upb(package, messages)
            peer = output / "c-peer"
            c_compiler(ROOT / "peer.c", peer, include, archive)
            peers["direct"] = (peer, direct_inputs)
    for name, (exe, commands) in peers.items():
        for r, actual in zip(rows, run([exe], input=commands).splitlines(), strict=True):
            if r[name] != actual:
                raise ValueError(f"{name} {r['mode']} {r['leaf_shape']} {r['layers']}: expected {r[name]}, got {actual}")
    for name in ("google", "candidate"):
        result = subprocess.run([peers[name][0], "--copy-merge"], text=True, capture_output=True)
        if result.returncode:
            raise ValueError(f"{name} generated copy/merge controls failed:\n{result.stderr}")
    print("Reproduced 126 cases on four paths; candidate size and append checks passed. Google and candidate passed copy/merge controls.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
