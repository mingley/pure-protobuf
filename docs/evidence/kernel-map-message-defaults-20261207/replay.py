#!/usr/bin/env python3
"""Replay message-valued map defaults, merge, required checks, depth and encoding."""
import argparse
import csv
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parent
VERSION = "4.35.1-release"


def run(command, **kwargs):
    return subprocess.check_output(command, text=True, **kwargs)


def only(items, label):
    if len(items) != 1:
        raise ValueError(f"expected one {label}, got {len(items)}")
    return items[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True, help="stock pbrs source directory")
    parser.add_argument("--candidate", type=Path, required=True, help="patched pbrs source directory")
    parser.add_argument("--output", type=Path, required=True, help="new scratch directory")
    parser.add_argument("--required-map", action="store_true",
                        help="compare commit 9934f8c and the follow-on required-field fix")
    args = parser.parse_args()
    if run(["protoc", "--version"]).strip() != "libprotoc 35.1":
        raise ValueError("this replay requires protoc 35.1")
    out = args.output.resolve()
    out.mkdir()
    os.environ.setdefault("CARGO_TARGET_DIR", str(out / "target"))
    generated = out / "generated"
    generated.mkdir()
    run(["protoc", f"-I{ROOT}", f"--rust_out={generated}",
         "--rust_opt=experimental-codegen=enabled,kernel=upb", ROOT / "maps.proto"])
    with (ROOT / "results.csv").open(newline="") as stream:
        rows = list(csv.DictReader(stream))
    names = {(r["field"], r["case"], r["check_required"], r["layers"]) for r in rows}
    if len(rows) != 105 or len(names) != len(rows):
        raise ValueError("expected 105 unique rows in results.csv")
    if args.required_map:
        # All other outcomes carry forward from the original candidate.
        key_fields = ("field", "case", "check_required", "layers")
        indexed = {tuple(r[k] for k in key_fields): r for r in rows}
        for row in rows:
            row["baseline"] = row["candidate"]
        with (ROOT / "required-map-updates.csv").open(newline="") as stream:
            for delta in csv.DictReader(stream):
                row = indexed[tuple(delta[k] for k in key_fields)]
                row.update(baseline=delta["baseline"], candidate=delta["candidate"])
    def payload(row):
        wire = bytes.fromhex(row["wire"])
        for i in range(int(row["layers"])):
            length = len(wire)
            prefix = bytearray([18 if i == 0 else 10])
            while length >= 128:
                prefix.append((length & 127) | 128)
                length >>= 7
            prefix.append(length)
            wire = prefix + wire
        return wire.hex()

    def command(row, wire):
        return f"{row['field']} {row['lookup_key']} {row['check_required']} {row['layers']} {wire}\n"

    wire = "".join(command(row, payload(row)) for row in rows)
    paths = {}
    for name, crate in [("google", None), ("baseline", args.baseline), ("candidate", args.candidate)]:
        package = out / name
        shutil.copytree(generated, package / "src")
        shutil.copyfile(ROOT / "driver.rs", package / "src/main.rs")
        dependency = (json.dumps("=" + VERSION) if crate is None else
                      '{package="pbrs",path=' + json.dumps(str(crate.resolve())) + '}')
        binary = "msg-map-" + name
        manifest = package / "Cargo.toml"
        manifest.write_text(f'[package]\nname="{binary}"\nversion="0.0.0"\nedition="2021"\n'
                            f'[workspace]\n[dependencies]\nprotobuf={dependency}\n')
        records = [json.loads(line) for line in run(["cargo", "build", "--quiet", "-j1", "--manifest-path", manifest,
                   "--message-format=json-render-diagnostics", "--bin", binary]).splitlines()]
        paths[name] = only([r["executable"] for r in records if r["reason"] == "compiler-artifact"
                            and r["target"]["name"] == binary and r["executable"]], binary)
        if crate is None:
            cargo = json.loads(run(["cargo", "metadata", "--manifest-path", manifest, "--locked", "--format-version=1"]))
            dep = only([p for p in cargo["packages"] if p["name"] == "protobuf" and p["version"] == VERSION and
                        p["source"] == "registry+https://github.com/rust-lang/crates.io-index"], "Google package")
            build = only([r for r in records if r["reason"] == "build-script-executed" and
                          r["package_id"] == dep["id"]], "pinned upb build script")
            include = Path(dep["manifest_path"]).parent / "libupb"
            archive = Path(build["out_dir"]) / "liblibupb.a"
            if not archive.is_file() or "static=libupb" not in build["linked_libs"] or f"native={archive.parent}" not in build["linked_paths"]:
                raise ValueError(f"Google build script did not link {archive}")
            paths["direct"] = out / "c-peer"
            run([os.environ.get("CC", "cc"), "-O0", f"-I{include}", f"-I{include / 'third_party/utf8_range'}",
                 ROOT / "peer.c", archive, "-o", paths["direct"]])
    for name, executable in paths.items():
        actual = run([executable], input=wire).splitlines()
        for row, value in zip(rows, actual, strict=True):
            if value != row[name]:
                raise ValueError(f"{name} field {row['field']} {row['case']} {row['wire']}: "
                                 f"expected {row[name]!r}, got {value!r}")
    # Reparse the candidate's actual bytes, including deep encodings summarized
    # by length in the fixture matrix. Each exception has a recorded peer result.
    full = run([paths["candidate"], "--full-wire"], input=wire).splitlines()
    forwards = [(row, value.split()[1]) for row, value in zip(rows, full, strict=True)
                if value != "ERR" and value.split()[1] != "encode-error"]
    forwarded = "".join(command(row, value) for row, value in forwards)
    peer = run([paths["direct"]], input=forwarded).splitlines()
    for (row, _), observed in zip(forwards, peer, strict=True):
        if observed != row["forwarded_to_c"]:
            raise ValueError(f"unexpected forwarding outcome: {row} got {observed!r}")
    if args.required_map:
        for name in ("google", "candidate"):
            run([paths[name], "--required-map-state"])
    print(f"Reproduced {len(rows)} rows on four paths and {len(forwards)} direct C "
          "reparses of successful candidate encodings.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
