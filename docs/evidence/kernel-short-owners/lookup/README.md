# Reading a verified protobuf prefix

**All three trials remain disabled.** The [single-field trial](#single-field-index)
put tiny gRPC requests ahead of both C peers. Tiny responses still
trailed them, and other records slowed down. Each table uses local
dev-loop medians in process CPU ns/op including destruction. Lower
is better. The repeat runs the identical baseline executable within
that screen.

## Prefix and payload cursors

[All 40 cases](screen/paired.csv) · [CPU and batch times](screen/raw.csv.gz) · [Allocations](screen/alloc.csv.gz) · [Test results](tests.txt)

The [lookup patch](lookup.patch.gz)
examines at most eight tags and skips discarded integers without decoding their values.
The [payload patch](payload.patch.gz) builds on it and reuses the
verifier's length decoder for bytes and child messages. Both preserve
the fallback for groups and longer prefixes.

| Record | Operation | Base | Repeat | Lookup | Both | C upb | FASTTABLE |
|---|---|---:|---:|---:|---:|---:|---:|
| Tiny request | Parse + read | 49.94 | 49.95 | 48.22 | 50.03 | 39.85 | 40.77 |
| Tiny response | Parse + read | 64.75 | 62.18 | 61.91 | 59.46 | 54.77 | 58.15 |
| Typical request | Clone + read | 31.13 | 30.89 | 25.95 | 22.09 | 292.15 | 264.25 |
| Typical response | Clone + read | 25.96 | 26.48 | 24.75 | 21.92 | 89.04 | 67.46 |
| Tiny GoogleMessage1 proto3 | Clone + read | 6.44 | 6.21 | 6.74 | 6.80 | 106.69 | 92.43 |
| Tiny GoogleMessage2 | Clone + read | 5.67 | 5.67 | 5.98 | 5.95 | 67.64 | 64.55 |

The stacked trial beat both Rust controls in 12/12 blocks on the tiny
response parse and read, but only 6/12 against FASTTABLE and 2/12
against amalgamated upb. The tiny request has no payload after its
varint. Neither trial beat either C build in any block there.

Both Rust trials lost 11/12 blocks against each Rust control on each
of the two tiny Google clone-and-read cases above. Those single-string
frames already have a direct getter. This run cannot attribute their
slowdown to the cursor itself. The stacked trial also lost 9/12 blocks
against the baseline for a plain parse of typical GoogleMessage1
proto2 and 10/12 for a plain clone of tiny GoogleMessage1 proto3. All Rust arms
matched allocation counts and requested bytes in every case.

## Single-field index

[All 40 cases](one/screen/paired.csv) · [CPU and batch times](one/screen/raw.csv.gz) · [Allocations](one/screen/alloc.csv.gz) · [Test results](one/tests.txt)

The [single-field patch](one.patch.gz) starts from the baseline.
It retains the field index of a verified singular varint or short
child message, so a missing sibling or a matching child can skip
the prefix scan. The lookup arm is a separate control. Compare
arms within each table. The two screens used different build
directories and the Rust binaries have different hashes.

| Record | Operation | Base | Repeat | Lookup | Single | C upb | FASTTABLE |
|---|---|---:|---:|---:|---:|---:|---:|
| Tiny request | Parse + read | 50.58 | 51.92 | 47.76 | 36.39 | 39.89 | 40.79 |
| Tiny response | Parse + read | 62.62 | 62.11 | 60.82 | 62.75 | 54.75 | 58.12 |
| Tiny request | Clone + read | 17.16 | 17.23 | 14.66 | 10.07 | 43.29 | 38.48 |
| Tiny response | Clone + read | 22.35 | 22.37 | 21.80 | 18.78 | 67.00 | 50.51 |
| Typical GoogleMessage1 proto2 | Parse + read | 383.91 | 379.65 | 386.94 | 392.92 | 729.70 | 511.17 |
| Typical GoogleMessage1 proto3 | Parse + read | 381.15 | 391.34 | 406.41 | 410.71 | 801.23 | 528.94 |
| Tiny GoogleMessage2 | Clone + read | 5.67 | 5.70 | 5.78 | 5.94 | 68.27 | 65.14 |
| Typical response | Clone | 4.46 | 4.53 | 4.47 | 4.71 | 84.96 | 63.31 |

The single-field arm beat each baseline in 12/12 blocks and each C
peer in 10/12 on tiny request parse and read. On tiny response parse
and read it beat C upb only once and FASTTABLE twice. It lost at
least 10/12 blocks against each baseline on typical GoogleMessage1
proto2 parse and read, tiny GoogleMessage2 clone and read, and plain
typical response clone. Allocation counts and requested bytes matched
the baseline throughout. Isolate the scalar check before attributing
the regressions to submessage handling.

## Method

The [record driver](https://github.com/mingley/pure-protobuf/blob/c573ed65599a31fe68bf7a85fb099ca97690c4be/bench/kernel/records.rs)
checks the parsed and cloned records. Reading computes a checksum
of field 1 or the gRPC payload body. Each of [ten fixtures](fixtures.sha256)
runs parse and clone with and without reading. The [runner](measure.py)
uses the stock batch sizes, 16 warmups then 256 timed batches. Each
role occupies each position twice over 12 shuffled rotations and
reversals per case, seed 7164. Each block uses a fresh process per
role on CPU 3 under one exclusive lock. Each paired table
reports median reference/candidate ratios over matched blocks.
Ratios above one favor the candidate. The median times use each
role's own samples. Separate counting builds run one batch per case.
C arena and Rust allocator counters have different meanings.

| Screen | Environment | UTC | Rust binaries |
|---|---|---|---|
| Prefix and payload | [Versions](versions.txt) | [Window](screen/timing.txt) | [SHA-256](rust.sha256) |
| Single field | [Versions](one/versions.txt) | [Window](one/screen/timing.txt) | [SHA-256](one/rust.sha256) |

[Peer and generated files](peers.sha256) · [Patched sources](sources.sha256)

The second build log reused the label `payload` for 61daae7c3.
Its version file uses `one` here to match the actual build, binary
hashes and recorded rotations.

Rust 1.100.0 release builds shared one source path and one target
directory. GCC 14.2 built both C peers with `-O3 -DNDEBUG`. One uses
the amalgamation from protobuf 4.35.1-release. The other uses the full
35.1 sources with `UPB_ENABLE_FASTTABLE`. The runner used the C
binaries and adjusted protoc 35.1 bindings from a prior 7ed36147
build. The C drivers, build scripts, schema inputs and binding adapter
match [c573ed655](https://github.com/mingley/pure-protobuf/commit/c573ed65599a31fe68bf7a85fb099ca97690c4be).
The Google Rust wrapper and batch binaries in the manifests were
unused. Each screen covers only record reads and their controls.

## Reproduce

From the repository root, validate 2,880 samples and 240 allocation rows per screen.

```bash
d=docs/evidence/kernel-short-owners/lookup
for dir in "$d/screen" "$d/one/screen"; do
  python3 -B "$d/report.py" "$dir" | cmp - "$dir/paired.csv"
done
```

For a fresh Linux run use the recorded Rust, protoc and GCC versions,
CMake, Python 3.10+ and an available CPU 3. Set `PBRS_BENCH_LOCK`
to the shared lock file on a busy host. The [script](replay.sh) builds
both C peers from the public baseline, checks the fixture, descriptor,
binding and patched source hashes, then reruns the comparison. New
binaries and timings can vary with the host and build paths. The
generated consumer tests below use each final arm separately.

```bash
d="$PWD/docs/evidence/kernel-short-owners/lookup"
out=$(mktemp -d)
bash "$d/replay.sh" "$out/first" payload
export LOOKUP_REF="$out/first/reference"
bash "$d/replay.sh" "$out/second" one
for trial in payload one; do
  git worktree add --detach "$out/test-$trial" c573ed65599a31fe68bf7a85fb099ca97690c4be
  (
    cd "$out/test-$trial"
    if [[ "$trial" == payload ]]; then
      gzip -dc "$d/lookup.patch.gz" | patch -s -p1
    fi
    gzip -dc "$d/$trial.patch.gz" | patch -s -p1
    export CARGO_TARGET_DIR="$out/tests-$trial" CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
    export RUST_TEST_THREADS=1 PBRS_VARINT_BULK_N=500000
    export BATCH_RS="$LOOKUP_REF/adjusted-current/generated.rs"
    export RECORDS="$LOOKUP_REF/adjusted-current/records"
    cargo fmt --all -- --check
    cargo test --locked -p pbrs --lib --test upb_kernel -- --test-threads=1
    cargo test --locked --release --manifest-path bench/kernel/Cargo.toml \
      --features records --test verified -- --test-threads=1
  )
done
```
