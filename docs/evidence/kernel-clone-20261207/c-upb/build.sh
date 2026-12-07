#!/usr/bin/env bash
# Usage: bash build.sh REPO FIXTURE_DIR PROTOBUF_CRATE LIBLIBUPB_A OUT_DIR
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(realpath "$1")
fixtures=$(realpath "$2")
package=$(realpath "$3")
archive=$(realpath "$4")
mkdir -p "$5"
out=$(realpath "$5")
python3 - "$repo/tonic-bench/Cargo.lock" "$package" "$archive" "$out" "${6:-captured}" <<'PY'
import hashlib
from pathlib import Path
import sys
import tarfile
import tomllib
lock, package, archive, out = map(Path, sys.argv[1:5])
version = "4.35.1-release"
entry, = (p for p in tomllib.loads(lock.read_text())["package"]
          if p["name"] == "protobuf" and p["version"] == version)
assert hashlib.sha256(package.read_bytes()).hexdigest() == entry["checksum"]
# A supplied archive must be the identified capture. A fresh source build can
# differ across toolchains; retain that identity with the replay outputs.
archive_hash = hashlib.sha256(archive.read_bytes()).hexdigest()
if archive_hash != "428ee54f9a4a8dc6e666143510747b9c8e11d6dca4c9d51c4543d670c526fd7d":
    if sys.argv[5] != "rebuilt-by-locked-cargo":
        raise ValueError("unexpected C archive digest: " + archive_hash)
    print("locked local C build differs from captured archive: " + archive_hash)
(out / "archive.sha256").write_text(archive_hash + "\n")
with tarfile.open(package, mode="r:gz") as src:
    for rel in ("upb/upb.h", "third_party/utf8_range/utf8_range.h"):
        target = out / "include" / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(src.extractfile(f"protobuf-{version}/libupb/{rel}").read())
PY
python3 "$here/inputs.py" "$repo/tonic-bench/checked_v4/codec_cases.u.pb.rs" "$fixtures" > "$out/inputs.h"
cp "$here/peer.c" "$out/peer.c"
opts=(-std=c11 -O3 -DNDEBUG -isystem "$out/include" -isystem "$out/include/third_party/utf8_range")
cc "${opts[@]}" "$out/peer.c" "$archive" -o "$out/peer"
cc "${opts[@]}" -DMETER "$out/peer.c" "$repo/docs/evidence/kernel-upb-lifecycle-20261207/stages/meter.c" "$archive" -o "$out/peer-meter"
"$out/peer" verify
"$out/peer-meter" verify
