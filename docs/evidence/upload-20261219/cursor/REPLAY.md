# Replaying the local cursor screen

The source was a09e3196e546dd8dd343f989fb6e71361b9bea5a. Its kernel and benchmark files match 3d7b081a2875b8d0c5a945ed710df6961032a6d3. Both local builds used the same archive directory, Cargo target and adjusted bindings. The five roles were the unmodified archive (`before`), the patched archive (`cursor`), the existing 3d7b081a build (`shipping`), its 94a5e8b8 reference (`base`) and C upb v35.1 FASTTABLE (`upb-fast`). Paths can affect code generation. Keep the independent shipping control.

Run the commands below in order from the repository root on Linux.
Use the [same toolchain](versions.txt). Leave CPU 3 free. The driver uses
a fresh target and compares two builds at the same path with the
independent 3d7b081a executable. First build the reference and extract
the batch descriptor.

```bash
here="$PWD/docs/evidence/upload-20261219/cursor"
root=$(mktemp -d)
export LOCK="$root/bench.lock"
export CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
ref="$root/reference"
git worktree add --detach "${ref}-source" 3d7b081a
(cd "${ref}-source" && BUILD_ONLY=1 flock -s "$LOCK" bash bench/kernel.sh "$ref" 94a5e8b8)
python3 -B - "$ref" <<'PY'
from pathlib import Path
import re, sys
ref = Path(sys.argv[1])
source = (ref / "protos/batch.u.pb.rs").read_text()
(table,) = re.findall(r'build_mini_table\("([^"\\]+)"\)', source)
(ref / "table").write_bytes(table.encode())
PY
```

Use a fresh directory for the patched and unmodified builds.

```bash
export CARGO_TARGET_DIR="$root/release-target"
out="$root/screen"
bash "$here/replay.sh" "$out" "$ref"
```

The tests use a detached checkout at a09e3196. The profile setting
affects debug tests only. The Miri step needs nightly with Miri and
rust-src installed. Omit the MIRI_TARGET_DIR line to skip that step.

```bash
git worktree add --detach "$root/tests" a09e3196
git -C "$root/tests" apply "$here/cursor.patch"
export CARGO_TARGET_DIR="$root/tests-target"
export MIRI_TARGET_DIR="$root/miri-target"
(cd "$root/tests" && bash "$here/check.sh" "$out" "$ref")
```

The [binary hashes](binaries.sha256) refer to the original builds.
To verify every role position and regenerate the stored table without
running a benchmark, use the following command from the repository root.

```bash
here=docs/evidence/upload-20261219/cursor
python3 -B "$here/paired.py" "$here" | cmp - "$here/paired.csv"
```
