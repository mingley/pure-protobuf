#!/usr/bin/env bash
# Run at the repository root after scripts/conformance.sh with Unix Makefiles.
# The negative text controls print expected parser errors on stderr.
set -euo pipefail

source_dir="$(cd "$(dirname "$0")" && pwd)"
root="$PWD"
out="$(mktemp -d "$root/target/extension-check.XXXXXXXX")"
(
  cd target/conformance-build
  build=CMakeFiles/conformance_test_runner.dir
  read -ra includes <<< "$(sed -n 's/^CXX_INCLUDES = //p' "$build/flags.make")"
  read -ra libs <<< "$(sed -n 's/^.* -o conformance_test_runner //p' "$build/link.txt")"
  c++ -std=c++17 "${includes[@]}" "$source_dir/extension.cc" -o "$out/reference" "${libs[@]}"
  ./protoc -I"$source_dir" --descriptor_set_out="$out/alias.fds" alias.proto
)
"$out/reference" vendor/google/conformance_fds.bin "$out/alias.fds" > "$out/results.csv"
diff -u "$source_dir/results.csv" "$out/results.csv"
cargo build --locked -p pbrs --lib --message-format=json-render-diagnostics > "$out/build.jsonl"
python3 - "$source_dir" "$out" <<'PYTHON'
import json
from pathlib import Path
import subprocess
import sys

source, out = map(Path, sys.argv[1:])
with (out / "build.jsonl").open() as stream:
    libraries = [Path(path) for msg in map(json.loads, stream)
                 if msg["reason"] == "compiler-artifact"
                 for path in msg["filenames"] if path.endswith((".rlib", ".so", ".dylib"))]
lib, = (path for path in libraries if path.stem.split("-")[0] == "libpbrs")
deps = sorted({f"-Ldependency={path.parent}" for path in libraries})
subprocess.run(["rustc", "--edition=2024", source / "check.rs", "--extern",
                f"pbrs={lib}", *deps, "-o", out / "check"], check=True)
PYTHON
"$out/check" "$out/results.csv" "$out/alias.fds"
