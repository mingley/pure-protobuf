#!/usr/bin/env python3
"""Replay pinned UTF-8 outcomes against two pbrs trees and official Google upb."""
import argparse
import csv
import difflib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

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


def parse_rows(binary, inputs, expected, column):
    actual = run([binary], input=inputs).splitlines()
    if len(actual) != len(expected):
        raise ValueError(f"{column}: received {len(actual)} outcomes for {len(expected)} rows")
    for row, outcome in zip(expected, actual):
        if outcome != row[column]:
            raise ValueError(f"{column}: {row['message']}.{row['case']} {row['input']} "
                             f"wire={row['wire_hex']}: expected {row[column]}, got {outcome}")
    return actual


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, type=Path, help="stock pbrs crate directory")
    parser.add_argument("--candidate", required=True, type=Path, help="candidate pbrs crate directory")
    parser.add_argument("--output", required=True, type=Path, help="new directory for generated sources and results")
    args = parser.parse_args()
    version = run(["protoc", "--version"]).strip()
    if version != "libprotoc 35.1":
        raise ValueError(f"requires libprotoc 35.1, found {version!r}")
    for path in [args.baseline, args.candidate]:
        if not (path / "Cargo.toml").is_file():
            raise ValueError(f"missing crate manifest at {path / 'Cargo.toml'}")
    output = args.output.resolve()
    output.mkdir()
    os.environ.setdefault("CARGO_TARGET_DIR", str(output / "target"))
    generated = output / "generated"
    generated.mkdir()
    run(["protoc", f"-I{ROOT}", f"--rust_out={generated}", "--rust_opt=experimental-codegen=enabled,kernel=upb",
         ROOT / "fixture.proto"])
    with (ROOT / "results.csv").open(newline="") as data:
        expected = list(csv.DictReader(data))
    if len(expected) != 54 or len({(row["case"], row["input"]) for row in expected}) != 54:
        raise ValueError("expected 54 unique field/input combinations in results.csv")
    inputs = "".join(f"{r['message']} {r['wire_hex']}\n" for r in expected)
    observed = {}
    for name, column, path in [("google", "google_rust_upb", None),
                               ("baseline", "pbrs_before", args.baseline),
                               ("candidate", "pbrs_after", args.candidate)]:
        package = output / name
        shutil.copytree(generated, package / "src")
        shutil.copyfile(ROOT / "driver.rs", package / "src/main.rs")
        dependency = (json.dumps("=" + GOOGLE_VERSION) if path is None
                      else '{ package = "pbrs", path = ' + json.dumps(str(path.resolve())) + ' }')
        binary = "utf8-" + name
        (package / "Cargo.toml").write_text(
            f'[package]\nname = "{binary}"\nversion = "0.0.0"\nedition = "2021"\n'
            f'[workspace]\n[dependencies]\nprotobuf = {dependency}\n')
        executable, messages = build(package, binary)
        observed[column] = parse_rows(executable, inputs, expected, column)
        if path is None:
            include, archive = google_upb(package, messages)
    direct = output / "c-peer"
    c_compiler(ROOT / "peer.c", direct, include, archive)
    observed["direct_c_upb"] = parse_rows(direct, inputs, expected, "direct_c_upb")
    with (output / "results.csv").open("w", newline="") as data:
        writer = csv.DictWriter(data, fieldnames=expected[0].keys(), lineterminator="\n")
        writer.writeheader()
        for i, row in enumerate(expected):
            writer.writerow({**row, **{column: values[i] for column, values in observed.items()}})
    policy_dir = output / "candidate/src/bin"
    policy_dir.mkdir()
    shutil.copyfile(ROOT / "policy/read_table.rs", policy_dir / "utf8-policy.rs")
    policy_reader, _ = build(output / "candidate", "utf8-policy")
    policy_peer = output / "c-policy"
    c_compiler(ROOT / "policy/check.c", policy_peer, include, archive)
    actual = run([sys.executable, ROOT / "policy/check.py", policy_peer, policy_reader])
    (output / "policy.csv").write_text(actual)
    expected_policy = (ROOT / "policy/results.csv").read_text()
    if expected_policy != actual:
        raise ValueError("policy rows changed:\n" + "".join(difflib.unified_diff(
            expected_policy.splitlines(True), actual.splitlines(True), fromfile="recorded", tofile="observed")))
    for name in ["pbrs_before", "pbrs_after"]:
        matches = sum(a == c for a, c in zip(observed[name], observed["direct_c_upb"]))
        print(f"{name}: {matches}/{len(expected)} agree with Google C/upb")
    print("Verified all 54 recorded rows on all four paths and all 36 descriptor policy rows.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
