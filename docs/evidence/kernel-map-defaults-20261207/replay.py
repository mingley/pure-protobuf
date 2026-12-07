#!/usr/bin/env python3
"""Check generated Maps.get/serialization and raw C/upb against recorded outcomes."""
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
    invalid_schema = subprocess.run(
        ["protoc", f"-I{ROOT}", f"--descriptor_set_out={out / 'invalid.pb'}", ROOT / "nonzero.proto"],
        capture_output=True, text=True,
    )
    if invalid_schema.returncode == 0 or "Enum value in map must define 0 as the first value" not in invalid_schema.stderr:
        raise ValueError(f"unexpected nonzero-first enum map compiler result: {invalid_schema.stderr}")
    with (ROOT / "results.csv").open(newline="") as stream:
        rows = list(csv.DictReader(stream))
    names = {(r["field"], r["case"], r["check_required"]) for r in rows}
    if len(rows) != 92 or len(names) != len(rows):
        raise ValueError("expected 92 unique rows in results.csv")
    wire = "".join(f"{r['field']} {r['lookup_key']} {r['check_required']} {r['wire']}\n" for r in rows)
    paths = {}
    for name, crate in [("google", None), ("baseline", args.baseline), ("candidate", args.candidate)]:
        package = out / name
        shutil.copytree(generated, package / "src")
        shutil.copyfile(ROOT / "driver.rs", package / "src/main.rs")
        dependency = (json.dumps("=" + VERSION) if crate is None else
                      '{package="pbrs",path=' + json.dumps(str(crate.resolve())) + '}')
        binary = "maps-" + name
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
    # Forward each successful candidate scalar output into the C decoder.
    # upb may reorder the fields of a synthetic entry held as unknown.
    scalar_outputs = [r for r in rows if int(r["field"]) not in (5, 6) and r["candidate"] != "ERR"]
    forwarded = "".join(f"{r['field']} {r['lookup_key']} {r['check_required']} {r['candidate'].split()[1]}\n"
                        for r in scalar_outputs)
    reparsed = run([paths["direct"]], input=forwarded).splitlines()
    for row, value in zip(scalar_outputs, reparsed, strict=True):
        if value != row["direct"]:
            raise ValueError(f"candidate scalar output changed Google's logical map: {row['field']} {row['case']}")
    print(f"Reproduced {len(rows)} rows on four paths; direct C accepted all {len(scalar_outputs)} "
          "successful forwarded scalar outputs with the same typed value and C re-encoding.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
