# Remembering a single varint field

**Keep both patches disabled.** Recording just the scalar field index
brought a tiny gRPC request below both C upb times. Typical
GoogleMessage1 parses slowed down for both proto2 and proto3.
The tiny response also remained behind both C builds. These results
stopped the trial before the 280-case comparison.

[All 40 cases](screen/paired.csv) · [CPU and batch times](screen/raw.csv.gz) · [Allocations](screen/alloc.csv.gz) · [Tests](tests.txt)

Both patches apply independently to [c573ed655](https://github.com/mingley/pure-protobuf/commit/c573ed65599a31fe68bf7a85fb099ca97690c4be).

- [Scalar](scalar.patch.gz) records the field index only for a single
  verified, singular varint with a one-byte tag and no required fields
  in its containing type. The first edit still decodes the owner.
- [Combined](one.patch.gz) also indexes short child messages and
  skips the tag on a matching lookup. The sample files call it `one`.

The [tiny request](../../../../bench/corpora/payloads/grpc-testing/request/tiny.bin)
has only a response size. The index answers the missing payload lookup
without scanning the wire again. The tiny response contains an actual
payload, which still needs a nested read.

## Results

Local dev-loop medians in process CPU ns/op, including destruction.
Lower is better. Repeat uses the identical baseline executable.

| Record | Operation | Base | Repeat | Combined | Scalar | C upb | FASTTABLE |
|---|---|---:|---:|---:|---:|---:|---:|
| Tiny request | Parse | 33.26 | 33.66 | 31.42 | 30.91 | 39.59 | 39.50 |
| Tiny request | Parse + read | 49.61 | 49.75 | 35.42 | 36.33 | 39.66 | 40.09 |
| Tiny request | Clone + read | 16.83 | 16.73 | 9.90 | 9.50 | 42.00 | 38.05 |
| Tiny response | Parse + read | 65.69 | 64.17 | 65.08 | 63.59 | 55.99 | 59.92 |
| Tiny response | Clone + read | 22.84 | 21.89 | 18.41 | 21.95 | 66.21 | 48.78 |
| Typical GoogleMessage1 proto2 | Parse | 367.56 | 367.56 | 373.05 | 384.65 | 722.46 | 509.83 |
| Typical GoogleMessage1 proto3 | Parse | 373.97 | 366.56 | 379.14 | 391.95 | 765.03 | 525.82 |
| Typical GoogleMessage1 proto2 | Parse + read | 386.35 | 388.13 | 396.91 | 396.99 | 733.26 | 510.72 |
| Typical GoogleMessage1 proto3 | Parse + read | 377.26 | 376.32 | 388.12 | 391.86 | 756.97 | 514.69 |
| Tiny GoogleMessage1 proto3 | Clone + read | 6.89 | 6.67 | 6.77 | 7.17 | 109.75 | 93.05 |
| Tiny GoogleMessage2 | Clone + read | 5.69 | 5.66 | 5.95 | 5.95 | 68.73 | 65.20 |

Scalar won 10/12 paired tiny request parse + reads against each C
peer, but only 2/12 and 1/12 on tiny responses against C upb and
FASTTABLE respectively. For typical GoogleMessage1 parses it won
0/12 against base and 1/12 against repeat on proto2, then 2/12
against each on proto3. Those fixtures are 507 and 495 bytes, outside
the 11-byte shortcut. The timings do not identify the cause of the
regression. All 40 Rust allocation counts and requested byte totals
matched the baseline for each variant.

## Method and replay

[Environment](versions.txt) · [UTC window](screen/timing.txt) · [Fixtures](fixtures.sha256) · [Patched sources](sources.sha256) · [Rust binaries](rust.sha256) · [Peers and bindings](peers.sha256)

The [runner](measure.py) uses the stock record driver. It reads field 1
for Google records and the payload body for gRPC records. All six
roles ran in fresh processes on CPU 3 under an exclusive lock. Twelve
shuffled rotations and reversals place each role in every position
twice. Each run uses 16 warmup and 256 measured batches. The
[report](report.py) takes the median of paired reference/candidate
ratios. Values above one favor the candidate. Counting builds measure
one separate batch. C arena counts and Rust allocator counts differ
in scope.

Rust 1.100.0 release builds reused a common path and target directory.
Both GCC 14.2 C peers used `-O3 -DNDEBUG`. C upb is the amalgamation
in protobuf 4.35.1-release. FASTTABLE uses the full 35.1 sources with
`UPB_ENABLE_FASTTABLE`. The recorded C peers and adjusted protoc 35.1
bindings came from 7ed36147 with the same drivers, adapter and corpus.
The Google Rust wrapper and batch binaries in the manifests were unused.

From the repository root, regenerate the table from 2,880 timed
samples and 240 allocation records.

```bash
d=docs/evidence/kernel-short-owners/scalar
python3 -B "$d/report.py" "$d/screen" | cmp - "$d/screen/paired.csv"
```

For a new run use Linux with CPU 3 available, the recorded compiler
versions, CMake and Python 3.10+. Set `PBRS_BENCH_LOCK` to the shared
lock path on a busy machine. The [replay](replay.sh) rebuilds the
peers and verifies fixture, binding and source hashes. Binary hashes
and timings can change with build paths and hosts. The scalar revision
passed formatting, 307 library tests, 67 upb kernel tests and 27
generated consumer tests.

```bash
set -eu
d="$PWD/docs/evidence/kernel-short-owners/scalar"
out=$(mktemp -d)
bash "$d/replay.sh" "$out/run"
git worktree add --detach "$out/check" c573ed65599a31fe68bf7a85fb099ca97690c4be
(
  cd "$out/check"
  gzip -dc "$d/scalar.patch.gz" | patch -s -p1
  export CARGO_TARGET_DIR="$out/tests" CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
  export RUST_TEST_THREADS=1 PBRS_VARINT_BULK_N=500000
  ref=${SCALAR_REF:-"$out/run/reference"}
  export BATCH_RS="$ref/adjusted-current/generated.rs"
  export RECORDS="$ref/adjusted-current/records"
  cargo fmt --all -- --check
  cargo test --locked -p pbrs --lib --test upb_kernel -- --test-threads=1
  cargo test --locked --release --manifest-path bench/kernel/Cargo.toml \
    --features records --test verified -- --test-threads=1
)
```
