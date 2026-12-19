# Replaying UK-07an

From this evidence directory, regenerate the tables directly from the compressed samples.

```bash
here=$PWD
for phase in screen control repeat; do
  python3 -B "$here/paired.py" "$here" "$phase" | cmp - "$here/$phase-paired.csv"
done
```

| Phase | Roles × blocks | Raw CPU samples | Allocations | Paired results | Executables |
| --- | --- | --- | --- | --- | --- |
| Scan screen | 11 × 22 | [5,324](screen.csv.gz) | — | [154](screen-paired.csv) | [SHA256](screen.sha256) |
| First control | 5 × 10 | [5,300](control.csv.gz) | [530](alloc.csv.gz) | [106](control-paired.csv) | [SHA256](control.sha256) |
| Second control | 7 × 14 | [10,388](repeat.csv.gz) | [742](repeat-alloc.csv.gz) | [318](repeat-paired.csv) | [SHA256](repeat.sha256) |

For fresh builds, use Linux x86-64 with CPU 3 available, the [toolchain](versions.txt), protoc 35.1 and a full pure-protobuf checkout. Keep `here` set, change to the repository root and run

```bash
out="$(mktemp -d)/kernel"
export LOCK="${TMPDIR:-/tmp}/pure-protobuf-bench.lock"
bash "$here/replay.sh" "$out"
git -C "$out/tree" apply "$here/second/inline-header.patch"
(cd "$out/tree" && bash "$here/check.sh" "$out" "$out/reference")
```

The replay builds C upb v35.1 FASTTABLE, 94a5e8b8 (`base`) and 3d7b081a (`shipping`) with `bench/kernel.sh`. A prepared reference containing the extracted `table` can be passed as a second argument and used in place of `$out/reference` for tests. The original run reused that reference. Its shipping kernel and benchmark sources match the 81f6bf09 rebuild (`before`). Every candidate used the rebuild's path, target and adjusted bindings. Paths can change code layout.

The driver checks the encoding and checksum, uses 256 batches per sample and rotates every role through every position twice in reversed neighbor orders. The seed is 7164. Builds share the lock. Timing holds it exclusively. `chosen` and `frame-header` are byte-identical. In the screen, `verified` checks the inline length, `frame` adds an empty variant, `header` aligns field indices, `probe` shares the mixed-frame lookup and `absent` specializes empty iterators. The release tests and strict library Clippy ran for all three control candidates. The original runtime and alloc-only checks covered 706f0bd9.
