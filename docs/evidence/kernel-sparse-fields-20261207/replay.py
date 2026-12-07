#!/usr/bin/env python3
"""Verify generated sparse field tags on pbrs, Google Rust and direct C/upb."""
import argparse
import csv
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import sys

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent
TABLES = {
    "Sparse": (1, 64, 4095),
    "Gaps": (1, 31, 62, 94, 157, 1180, 1181, 1212, 1213, 1244, 536870911),
}


def varint(value):
    data = bytearray()
    while value >= 128:
        data.append((value & 127) | 128)
        value >>= 7
    data.append(value)
    return data


def wire(pairs):
    return b"".join(varint(n << 3) + varint(v) for n, v in pairs).hex() or "-"


def cases():
    for name, tags in TABLES.items():
        prefix = [(1, 1)] if name == "Sparse" else []
        probes = set(tags)
        for number in tags:
            probes.update(n for n in (number - 1, number + 1) if 0 < n <= 536870911)
        for number in sorted(probes):
            yield name, f"parse_{number}", f"{name} {wire(prefix + [(number, 7)])}"
        for number in tags:
            yield name, f"set_{number}", f"{name} {wire(prefix)} {number}=7"
    pairs = [(1181, 1), (1213, 2), (1212, 3), (1244, 4)]
    yield "Gaps", "parse_two_oneofs", f"Gaps {wire(pairs)}"
    yield "Gaps", "set_two_oneofs", "Gaps - " + " ".join(f"{n}={v}" for n, v in pairs)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True, help="pure-protobuf checkout with existing peer build helpers")
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="new replay directory")
    args = parser.parse_args()
    helper = args.repo / "docs/evidence/kernel-utf8-20261207/replay.py"
    spec = importlib.util.spec_from_file_location("utf8_replay", helper)
    common = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(common)
    if common.run(["protoc", "--version"]).strip() != "libprotoc 35.1":
        raise ValueError("requires libprotoc 35.1")
    output = args.output.resolve()
    output.mkdir()
    os.environ.setdefault("CARGO_TARGET_DIR", str(output / "target"))
    generated = output / "generated"
    generated.mkdir()
    common.run(["protoc", f"-I{ROOT}", f"--rust_out={generated}",
                "--rust_opt=experimental-codegen=enabled,kernel=upb", ROOT / "fields.proto"])
    source = (generated / "fields.u.pb.rs").read_text()
    descriptors = re.findall(r'build_mini_table\("([^"]+)"\);', source)
    if len(descriptors) != len(TABLES):
        raise ValueError("expected two protoc-generated message descriptors")

    rows = list(cases())
    inputs = "".join(line + "\n" for _, _, line in rows)
    results = {}
    for name, path in [("google", None), ("baseline", args.baseline), ("candidate", args.candidate)]:
        package = output / name
        shutil.copytree(generated, package / "src")
        shutil.copyfile(ROOT / "driver.rs", package / "src/main.rs")
        dependency = (json.dumps("=4.35.1-release") if path is None else
                      '{package="pbrs",path=' + json.dumps(str(path.resolve())) + '}')
        binary = "sparse-tags-" + name
        (package / "Cargo.toml").write_text(
            f'[package]\nname="{binary}"\nversion="0.0.0"\nedition="2021"\n'
            f'[workspace]\n[dependencies]\nprotobuf={dependency}\n')
        executable, messages = common.build(package, binary)
        results[name] = common.run([executable], input=inputs).splitlines()
        if name == "google":
            include, archive = common.google_upb(package, messages)
            peer = output / "direct-c"
            common.c_compiler(ROOT / "peer.c", peer, include, archive)
            results["direct"] = common.run([peer, *descriptors], input=inputs).splitlines()

    with (output / "results.csv").open("w", newline="") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["message", "case", "input", "baseline", "candidate", "google", "direct"])
        for row, base, candidate, google, direct in zip(rows, results["baseline"], results["candidate"],
                                                      results["google"], results["direct"], strict=True):
            writer.writerow([*row, base, candidate, google, direct])
            if candidate != google or candidate != direct:
                raise ValueError(f"{row[:2]}: candidate {candidate!r}, Google {google!r}, C {direct!r}")
    if (output / "results.csv").read_bytes() != (ROOT / "results.csv").read_bytes():
        raise ValueError("outputs differ from the pinned results.csv")
    matches = sum(a == b for a, b in zip(results["baseline"], results["direct"], strict=True))
    print(f"{len(rows)} public wire and setter cases: baseline {matches}, candidate {len(rows)} "
          "agree with Google Rust and C/upb")


if __name__ == "__main__":
    main()
