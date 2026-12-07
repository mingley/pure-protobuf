#!/usr/bin/env python3
"""Run the same generated-view copy controls against one already built Rust kernel."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
REGRESSIONS = {
    "absent_address_copies_clear_previous_fields_and_remain_writable",
    "copied_defaults_in_map_and_repeated_fields_are_independently_mutable",
    "default_person_copy_allows_new_map_repeated_and_nested_entries",
    "to_owned_on_chained_absent_getters_accepts_fields_and_remains_independent",
    "typed_child_in_a_oneof_can_replace_the_other_case_after_copying_a_default",
}
SELF_COPY = "raw_pbrs_self_copy_preserves_typed_and_unknown_fields"


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def kernel_artifact(cargo_output, name):
    rows = [json.loads(line) for line in cargo_output.read_text().splitlines() if line.strip()]
    artifacts = [row for row in rows if row.get("reason") == "compiler-artifact"]
    kernels = {
        (Path(filename), Path(row["manifest_path"]))
        for row in artifacts if row["target"]["name"] == name and "lib" in row["target"]["kind"]
        for filename in row["filenames"] if filename.endswith(".rlib")
    }
    if len(kernels) != 1:
        raise ValueError(f"expected one {name} rlib in Cargo output, found {kernels}")
    library, manifest = kernels.pop()
    dependency_paths = {
        Path(filename).parent for row in artifacts for filename in row["filenames"]
        if Path(filename).suffix in {".rlib", ".so", ".dylib", ".dll"}
    }
    native_paths = {
        entry for row in rows if row.get("reason") == "build-script-executed"
        for entry in row.get("linked_paths", [])
    }
    searches = [f"dependency={path}" for path in sorted(dependency_paths)] + sorted(native_paths)
    return library, manifest, searches


def archive_identity(crate, manifest):
    """Match the unpacked build source to the archive whose digest is reported."""
    matched = 0
    source = manifest.parent
    revision = None
    with tarfile.open(crate, mode="r:gz") as package:
        for member in package:
            if not member.isfile():
                continue
            parts = Path(member.name).parts
            if len(parts) < 2 or ".." in parts or Path(member.name).is_absolute():
                raise ValueError(f"invalid archive member: {member.name}")
            relative = Path(*parts[1:])
            data = package.extractfile(member).read()
            if (source / relative).read_bytes() != data:
                raise ValueError(f"built source differs from archive at {relative}")
            if relative == Path(".cargo_vcs_info.json"):
                revision = json.loads(data)["git"]["sha1"]
            matched += 1
    if not matched or not revision:
        raise ValueError("expected the packaged source and .cargo_vcs_info.json")
    return {"crate": crate.name, "sha256": sha256(crate), "vcs": revision, "matched_files": matched}


def run(args, work):
    repo = args.repo.resolve()
    lib_name = "protobuf" if args.runtime == "google" else "pbrs"
    library, manifest, search_paths = kernel_artifact(args.artifacts, lib_name)
    record = {
        "runtime": args.runtime,
        "rustc": subprocess.check_output([args.rustc, "--version"], text=True).strip(),
        "protoc": subprocess.check_output([args.protoc, "--version"], text=True).strip(),
        "rlib_sha256": sha256(library),
    }
    if record["protoc"] != "libprotoc 35.1":
        raise ValueError(f"expected protoc 35.1, found {record['protoc']}")
    if args.archive:
        if args.runtime != "pbrs":
            raise ValueError("--archive requires --runtime pbrs")
        record["archive"] = archive_identity(args.archive, manifest)
    modules = {"rust_out_person": repo / "rust_out_person/src/generated.rs"}
    generated_hashes = {"person": sha256(repo / "rust_out_person/src/person.u.pb.rs")}
    for name, schema in (("tree", repo / "tests/proof/owned_messages/proof.proto"),
                         ("codec", repo / "proto/codec_cases.proto")):
        output = work / name
        output.mkdir()
        subprocess.run([args.protoc, "-I", schema.parent, f"--rust_out={output}",
                        "--rust_opt=experimental-codegen=enabled,kernel=upb", schema], check=True)
        modules[name] = output / "generated.rs"
        generated_hashes[name] = sha256(output / f"{schema.stem}.u.pb.rs")
    record["generated_sha256"] = generated_hashes
    driver = ["extern crate protobuf as pbrs;"]
    for name, path in modules.items():
        driver.append(f"#[path={json.dumps(str(path), ensure_ascii=False)}] mod {name};")
    for path in (repo / "rust_out_person/tests/roundtrip.rs", HERE / "controls.rs"):
        driver.append(f"include!({json.dumps(str(path), ensure_ascii=False)});")
    entry = work / "main.rs"
    entry.write_text("\n".join(driver) + "\n")
    executable = work / "controls"
    command = [args.rustc, "--edition=2024", "--test", "-Awarnings", "-Copt-level=0", "-Cstrip=symbols",
               "--extern", f"protobuf={library}"]
    if args.runtime == "pbrs":
        command.extend(["--cfg", "pbrs_self_copy"])
    for search in search_paths:
        command.extend(["-L", search])
    subprocess.run([*command, entry, "-o", executable], check=True)
    result = subprocess.run([executable, "--test-threads=1", "--color", "never"],
                            capture_output=True, text=True)
    cases = dict(re.findall(r"^test (\w+) \.\.\. (ok|FAILED)$", result.stdout, re.MULTILINE))
    if args.runtime == "pbrs":
        record["raw_self_copy"] = cases.pop(SELF_COPY, None)
    record["public_cases"] = cases
    failures = {case for case, outcome in cases.items() if outcome == "FAILED"}
    expected = REGRESSIONS if args.expect == "regressed" else set()
    if (len(cases) != 8 or failures != expected or (result.returncode == 0) != (not expected)
            or record.get("raw_self_copy", "ok") != "ok"):
        raise RuntimeError(f"unexpected result\n{result.stdout}{result.stderr}")
    return record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path.cwd(), help="checkout containing the generated Person tests")
    parser.add_argument("--runtime", choices=("pbrs", "google"), required=True)
    parser.add_argument("--artifacts", type=Path, required=True, help="Cargo build --message-format=json output")
    parser.add_argument("--archive", type=Path, help="pbrs .crate to verify against the unpacked build source")
    parser.add_argument("--expect", choices=("passing", "regressed"), default="passing")
    parser.add_argument("--rustc", default=os.environ.get("RUSTC", "rustc"))
    parser.add_argument("--protoc", default=os.environ.get("PROTOC", "protoc"))
    parser.add_argument("--output", type=Path, help="write the result as JSON to this path")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pbrs-copy-view-") as directory:
        record = run(args, Path(directory))
    serialized = json.dumps(record, indent=2, sort_keys=True) + "\n"
    if args.output:
        args.output.write_text(serialized)
    else:
        print(serialized, end="")


if __name__ == "__main__":
    main()
