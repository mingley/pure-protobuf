# Run benchmarks

[**Performance at a glance**](README.md) · [Detailed results](../benchmarks.md) · [Measurement rules](../benchmark-contract.md)

[Rebuild the Google kernel comparison](../evidence/kernel-neighbor-copies/README.md#rebuild-the-comparison) · [57 parses and 57 deep clones](../evidence/kernel-neighbor-copies/table.md)

## Find the largest gaps

From the repository root, replay the [1.5× target table](README.md#target-coverage)
with Python 3.12. These commands read the pinned captures locally without
building crates or sending requests.

```sh
python3 -B docs/benchmarks/targets.py --summary
python3 -B docs/benchmarks/targets.py --overview
python3 -B docs/benchmarks/targets.py --packed
python3 -B docs/benchmarks/targets.py --kernel
python3 -B docs/benchmarks/targets.py --sx-reads
python3 -B docs/benchmarks/targets.py --sx-server
python3 -B docs/benchmarks/targets.py --sx-clients
python3 -B docs/benchmarks/targets.py
python3 -B docs/benchmarks/targets.py --cases
```

The last command ranks each operation by its worst repeat. Start with a
ratio below 1 to investigate a loss. A ratio of 1.5 means two thirds of
the peer's time or 50% more successful throughput, depending on the metric. Compare latency
and throughput separately.

For SX client CPU, filter the last report with `grep 'raw h2.*CPU'`.
It divides the raw driver's process CPU seconds by completed exchanges,
converts to microseconds and compares with pbrs in the same repeat.
The raw driver sends prebuilt frames. CPU includes client codec work
when the driver uses a codec.

For a [Google-generated writer comparison](../evidence/kernel-packed-writes/int64-size/README.md#replay),
the following commands check the saved allocation and instruction counts,
then replay both sets of 24 paired CPU comparisons against C upb per input.

```sh
d=docs/evidence/kernel-packed-writes
python3 -B "$d/int64-size/check.py"
python3 -B "$d/item-size/short.py" "$d/int64-size"
python3 -B "$d/varints/timing.py" "$d/int64-size/a"
python3 -B "$d/varints/timing.py" "$d/int64-size/repeat/a"
```

## Replay the source measurements

Replay the [fixed32 comparison](../evidence/packed-fixed-shared/README.md#reproduce)
and [SX buffer trial](../evidence/sx-frame-growth/reserve/live/README.md#replay)
separately. The latter compares two pbrs builds.

```sh
d=docs/evidence/packed-fixed-shared
python3 -B "$d/test_compare.py"
python3 -B "$d/compare.py" | diff -u "$d/table.md" -
python3 -B "$d/compare.py" --equal | diff -u "$d/equal.md" -
d=docs/evidence/sx-frame-growth/reserve/live
python3 -B "$d/check.py" | diff -u "$d/table.md" -
```

For the [latest Google-generated parse and clone comparison](../evidence/kernel-neighbor-copies/README.md),
check both builds, the second clone, longer and allocator controls,
profiles and transfers. The [deadline checks](../evidence/sv-09f/README.md),
[server worker measurements](../evidence/rx-10v/worker/README.md),
[offer generator](../evidence/cl-09p/lag/README.md) and
[packed edits](../evidence/sx-packed-replay/README.md) also
have offline replays. Their diagnostic results leave the standard SX
and RPC scores unchanged.

```sh
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-neighbor-copies
python3 -B "$d/verify.py" "$p"
python3 -B "$d/check_ownership.py" "$p/ownership"
prev=docs/evidence/kernel-dictionary-clones
python3 -B "$prev/memory.py" "$p"
python3 -B "$p/check.py"
python3 -B docs/evidence/kernel-distinct-owners/test_check.py
python3 -B docs/evidence/kernel-distinct-owners/check.py | diff -u docs/evidence/kernel-distinct-owners/table.md -
python3 -B "$p/pairs.py" | diff -u "$p/pairs.md" -
python3 -B "$prev/spread.py" "$p/spread.jsonl" | diff -u "$p/spread.md" -
python3 -B docs/evidence/kernel-payload-lifetime/widths.py "$p/widths.jsonl" | diff -u "$p/widths.md" -
python3 -B docs/evidence/kernel-empty-clone-control/check.py
bash docs/evidence/kernel-empty-clone-control/widths/replay.sh
python3 -B docs/evidence/sv-09f/check.py
python3 -B docs/evidence/cl-09p/phase/test_phase.py
python3 -B docs/evidence/cl-09p/lag/test_lag.py
python3 -B docs/evidence/rx-10v/worker/test_worker.py
python3 -B docs/evidence/rx-10v/wake/test_wake.py
python3 -B docs/evidence/sx-packed-replay/check.py docs/evidence/sx-packed-replay

python3 -B docs/evidence/kernel-distinct-payloads/allocator.py "$p" | diff -u "$p/allocator.md" -
python3 -B "$d/table.py" "$p" | diff -u "$p/table.md" -
python3 -B "$d/longer.py" "$p" | diff -u "$p/longer.md" -
python3 -B docs/evidence/rx-10v/test_cadence.py
python3 -B docs/evidence/rx-10v/results.py | diff -u docs/evidence/rx-10v/results.md -
python3 -B docs/evidence/cl-09p/test_compare.py
python3 -B docs/evidence/sx-packed-write-traffic/check_traffic.py docs/evidence/sx-packed-write-traffic
python3 -B docs/evidence/sx-packed-mutation/test_timing.py
```

Check the [December 14 Prost survey](README.md#generated-rust) and
[December 16 Tonic comparison](README.md#grpc-with-the-same-codec) without
a Rust build. Use the same commands after refreshing the tables.

```sh
python3 -B docs/evidence/readme-20261214/summary.py --codec-only
bash docs/evidence/packed-push-20261216/replay.sh
bash docs/evidence/packed-inline-20261216/replay.sh
bash docs/evidence/packed-first-write-20261216/replay.sh
d=docs/evidence/typed-serialize-20261216/empty
python3 -B "$d/paired.py"
python3 -B "$d/paired.py" --slice
python3 -B "$d/paired.py" --costs
python3 -B "$d/screen.py" "$d/screen.json"
python3 -B docs/evidence/cl-09g/replay.py
python3 -B docs/evidence/cl-09h/replay.py
python3 -B docs/evidence/cl-09i/replay.py
python3 -B docs/evidence/grpc-endpoints-20261216/report.py
python3 -B docs/evidence/grpc-endpoints-20261216/test_delivery.py
python3 -B docs/evidence/rx-10f/report.py
python3 -B docs/evidence/rx-10f/test_delivery.py
python3 -B docs/evidence/rx-10g/scheduler.py
python3 -B docs/evidence/rx-10g/test_scheduler.py
python3 -B docs/evidence/rx-10h/stages.py
python3 -B docs/evidence/rx-10h/test_stages.py
python3 -B docs/evidence/cl-09e/compare.py
python3 -B docs/evidence/cl-09e/recheck.py
python3 -B docs/evidence/cl-09e/test_compare.py
python3 -B docs/evidence/cl-09f/warm.py
python3 -B docs/evidence/cl-09f/test_warm.py
python3 -B docs/evidence/kernel-byte-headers/check.py
python3 -B docs/evidence/kernel-byte-runs/check.py
python3 -B docs/evidence/kernel-empty-bytes/check.py
python3 -B docs/evidence/reflection-json-misses/check.py
python3 -B bench/sx/client/report.py docs/evidence/sx-client/one-core.jsonl --server tonic
python3 -B bench/sx/client/report.py docs/evidence/sx-client-go/one-core.jsonl --server go
python3 -B docs/benchmarks/test_targets.py
```

To collect fresh results, use the [Prost survey](../evidence/readme-20261214/README.md#rerun-locally),
[packed ID controls](../evidence/packed-push-20261216/README.md#build-and-replay),
[Google-generated parser](../evidence/kernel-empty-bytes/README.md#replay)
and the [gRPC comparison with Tonic](../evidence/grpc-endpoints-20261216/README.md#reproduce).
Each has a separate source revision and build procedure. The tests check
the printed tables against the archived data.

Run commands from the repository root with Rustup, Python 3 and `protoc`
installed. Rustup selects Rust 1.100.0 for this checkout. When comparing
commits in separate worktrees, set `RUSTUP_TOOLCHAIN=1.100.0` for both builds.
Keep results in a new directory so older runs remain reproducible.

## gRPC client and server

For a quick local comparison using only the Rust harness:

```sh
bench_output=$(mktemp -d)
cargo run --locked --release --manifest-path rpc-bench/Cargo.toml -- \
  smoke --quick --output "$bench_output/quick.json"
```

Omit `--quick` to run the standard smoke benchmark. Both modes run the
native and Tonic stacks in one process and print the tables and gate results.
The harness saves the report even when a fairness or performance gate returns a failure.
Inspect failing rows before drawing conclusions from short smoke timings.

### Read streaming results

Each streaming round in `smoke` and `client` completes **one RPC**.
JSON `throughput_qps` measures successful RPCs per second. To reproduce
the CLI rate, divide the count below by `metrics.duration_nanos / 1e9` and
round to the nearest integer. The gate uses the best rate after warmup.

| Quick workload | Messages sent / received | CLI unit | Count in `metrics` |
| --- | ---: | --- | --- |
| Download | 1 / 20 | messages/s | `messages_received` |
| Upload | 20 / 1 | messages/s | `messages_sent` |
| Ping-pong | 8 / 8 | round trips/s | `messages_received` |

Only the download replies and upload requests carry 1 KiB payloads.
Byte counts exclude control fields and framing. Round zero is the warmup.
The [matrix](../../scripts/rpc-bench-matrix.py) keeps it in the raw JSON
and skips rows with `start_end.warmup_completed` set to `false` in both
endpoint tables. Quick mode has one measured streaming round per transport.

Older streaming reports, including [`6892ee6`](https://github.com/mingley/pure-protobuf/commit/6892ee61ae4128dfc67a209dfc7bb79742f556ce),
counted messages or pairs as RPCs and included warmup in comparisons.
Check the revision before combining reports. The separate `load` command
already counts successful RPCs through drain.

### Check CPU attribution

In [matrix reports](../../scripts/rpc-bench-matrix.py),
`pair_saturation_checks[]` holds the process measurements for each
client/server pair. When the matrix covers one pair, its totals also
appear at the top level.

A process measurement shared by multiple rounds includes warmup and
cannot give CPU per RPC for one round. The endpoint tables show `N/A`
(JSON `null`) for unavailable values. They retain independent per-case
measurements. A percent change requires both values and a positive
baseline. Use [separate endpoint processes](#collect-separate-endpoint-measurements)
to measure CPU for a single workload.

### Check which libraries ran

The [benchmark lockfile](../../rpc-bench/Cargo.lock) selects the exact
versions. Check `runs[].tool_pins` for the transport on each row. For
`fairness --smoke` the same fields live under `source`. The native
transport's `peer_version` is the version of `pbrs-grpc`. The Tonic
transport reports the Tonic version. `pbrs_version` identifies the
protobuf library in both cases.

```sh
python3 - "$bench_output/quick.json" <<'PYTHON'
import json, sys
with open(sys.argv[1]) as report:
    pins = [row["tool_pins"] for row in json.load(report)["runs"]]
for peer, version, pbrs in sorted({(p["peer_implementation"], p["peer_version"],
                                    p["pbrs_version"]) for p in pins}):
    print(f"{peer} {version}, pbrs {pbrs}")
PYTHON
```

Earlier reports can show the benchmark executable's version in
`pbrs_version` or stale transport versions. Check the lockfile at the
recorded source revision when reading those archives.

### Collect separate endpoint measurements

Use separate endpoint processes for CPU attribution. The
[official QPS runner](../../scripts/grpc-qps-interop.sh) additionally needs a
Go or C++ driver and the pinned reference tools described in the RPC guide.

For separate client/server allocation measurements, start with a clean
checkout and freeze its executable:

```sh
source_commit=$(git rev-parse HEAD)
bench_output=$(mktemp -d)
python3 scripts/build-rpc-bench.py --source "$source_commit" --output "$bench_output/build"
python3 scripts/grpc-load-smoke.py \
  --binary "$bench_output/build/rpc-bench" \
  --build-record "$bench_output/build/build.json" \
  --allocation-counts --payloads=1024 --rpc-count=20 --duration=60 \
  --output "$bench_output/results"
```

Read `report.json` first, then the failing cell's `run.json` and endpoint logs.
The harness checks terminal RPC counts and records the source and binary hashes.
This example runs 320 cells: four client profiles, four server profiles, five
call shapes, plaintext/TLS and identity/gzip. Each cell attempts 20 RPCs with a
60-second load-generation limit; the full run can take several minutes. An
interrupted run keeps `manifest.json` and completed cell files; `report.json`
is written when the matrix finishes.

The builder enables allocation counters by default. Omitting the runner's
`--allocation-counts` flag does not remove instrumentation from that binary.
For CPU and latency diagnostics, build and record a separate binary with the
benchmark package's Cargo allocation-count feature disabled:

```sh
source_commit=$(git rev-parse HEAD)
bench_output=$(mktemp -d)
python3 scripts/build-rpc-bench.py --source "$source_commit" \
  --no-allocation-counts --output "$bench_output/build"
python3 scripts/grpc-load-smoke.py \
  --binary "$bench_output/build/rpc-bench" \
  --build-record "$bench_output/build/build.json" \
  --payloads=1024 --rpc-count=20 --duration=60 \
  --output "$bench_output/results"
```

The build record checks the Cargo command and the benchmark package's resolved
artifact features as well as source, binary and log hashes. The runner retains
and hashes its build verifier when using a record. A verified plain build
cannot be used for allocator snapshots. Use an external or ignored output
directory: for a verified run inside the measured checkout, all known output
files must be Git-ignored. The runner checks them before starting cells and
revalidates the source afterwards; unexpected tool files or concurrent changes
can still fail the run. Verified source checkouts must not mark tracked files
`assume-unchanged` or `skip-worktree`; this also excludes typical sparse
checkouts. Use a full checkout with those index flags cleared.

`source.patch` records tracked edits in the measured checkout at capture
start; `harness.patch` records tracked edits in the driver checkout. Their
hashes appear in the report. Each is the tracked worktree's net diff from
HEAD; it does not preserve index staging separately, untracked files or dirty
submodule contents. Git index flags and configuration can hide some tracked
changes, so these are not byte-for-byte checkout attestations. `dirty` and
`harness_dirty` request untracked files at capture start. Without a
build record, `source_verified` is false and `source_unchanged` does not
verify source drift.

Cargo's package feature list records its resolution, not every effect on the
executable: custom Rust flags or compiler wrappers can alter compilation, and
dependency feature unification is separate. Inspect those inputs and the
dependency graph before comparison; this record alone does not prove the
compiled executable has no allocation instrumentation.

The no-counter source-pinned builder must exist in the source checkout being
built. Older checkouts with the legacy builder can only produce its instrumented
record; the current driver can still validate those legacy records. Building an
older uninstrumented baseline needs a separate verified build workflow.

The [RPC harness guide](../../rpc-bench/README.md) covers all call shapes,
compression, TLS, open-loop arrivals and independent peers. For noise payloads,
both endpoints need matching `--payload-pattern=noise`, `--payload-seed`,
`--req-bytes` and `--resp-bytes`; that mode currently requires Prost messages.
The [encode evidence capsule](../evidence/grpc-encode-reuse-20261026/README.md)
retains the exact drivers and commands for the one/four/64-message comparisons.
The [server CPU follow-up](../evidence/performance-fixes-20261027/README.md)
adds separate CPU captures for wake coalescing.

## Development-loop comparisons

The [development-loop harness](../../bench/devloop/README.md) combines codec,
RPC and generator comparisons. Its RPC reports identify the canonical prepared
input and its encoded length. Compare those fields across processes, while
keeping semantic and wire-length checks enabled. Map serialization order can
vary without changing the prepared message.

For short and full server-stream bursts, use the [opt-in burst
diagnostic](../../bench/devloop/README.md#opt-in-server-stream-burst-diagnostic).
The [Query allocation diagnostic](../../bench/devloop/QUERY-ALLOC.md) separates
request cloning, decoding, field reads and response encoding.

Use a fresh inventory when collecting the standalone tonic transport matrix.
The collector derives qualified and blocked counts from that inventory; an old
488-cell selection does not describe the current 512 qualified states. Legacy
records remain readable, but missing input metadata cannot qualify a new
capture. See the [accounting follow-up](../evidence/readiness-followup-20261102/README.md#benchmark-inputs-and-qualification)
for the detecting failure and repair scope.

<a id="replay-the-prost-survey"></a>
## Replay the December 7 Prost survey

This [earlier survey](../evidence/codec-candidate-20261207/README.md)
reached 3× in six comparisons. The [December 14 survey](../evidence/readme-20261214/README.md#protobuf-with-owned-output)
reached 3× in seven. Run the earlier comparison from the repository root.

```sh
python3 -B docs/evidence/codec-candidate-20261207/replay.py --prost-target 3
```

The script verifies the sample hashes. For each operation it prints the counts
from the three processes, then the count and names of fixtures that reached
the target in all three. For example, first encode shows `[3, 2, 3]`, with
`nest_d8` and `packed_256` qualifying every time. Across the 140 pairs,
63 were slower than Prost in every process.
Omit the flag to reproduce the original 2× report.
[Results by operation](../scoreboard.md#generated-bindings-and-reflection)

## Message codecs

For owned and borrowed byte buffers, the [mixed-byte ownership diagnostic](../../bench/devloop/README.md#opt-in-mixed-byte-ownership-diagnostic)
compares construction and serialization allocations for pbrs and Prost.
Its measured scope includes the source buffers and message drop.

Use the default [codec survey](../../tonic-bench/README.md) build for encode,
decode and field-access timings against Prost and upb. Build separately with
`allocation-counts` to measure retained Rust heap. Use `owned-output` to
compare first and repeated encodes that return owned bytes. Keep parse-only,
parse-and-read, owned messages and borrowed views separate. Include first
encode and unchanged repeated encode because they exercise different work.

To see which fixtures still take longer than each peer, save the survey
and summarize its raw samples. This command uses a C compiler for upb.

```sh
bench_output=$(mktemp -d)
PURE_PROTOBUF_CHECKED_V4=1 cargo run --locked --release \
  --manifest-path tonic-bench/Cargo.toml --features owned-output > "$bench_output/survey.txt"
python3 tonic-bench/summary.py "$bench_output/survey.txt" --losses
```

Check those samples against the 1.5× minimum. Use 2 or 3 for the stretch goals.

```sh
python3 tonic-bench/summary.py "$bench_output/survey.txt" --prost-target 1.5 --losses
```

For each operation, the target report divides Prost's median time by pbrs's
median time on each fixture. It counts every ratio at or above the target as
meeting it, includes marked holdouts, and names the lowest-ratio fixture.
`--losses` lists all misses, including a pbrs win below 1.5×. Counts use
unrounded ratios. This survey measures generated-message APIs. Wire-kernel
comparisons require separate measurements, and mutation timings appear in
their own table in the full report.

For a quick depth-64 read-all probe using the pinned Prost harness:

```sh
cargo run --locked --release --manifest-path tests/proof/codec_benchmark/Cargo.toml \
  -- nested_64 pbrs read_all 10000 3
cargo run --locked --release --manifest-path tests/proof/codec_benchmark/Cargo.toml \
  --features owned-messages -- nested_64 pbrs read_all 10000 3
cargo run --locked --release --manifest-path tests/proof/codec_benchmark/Cargo.toml \
  --features owned-messages -- nested_64 prost read_all 10000 3
```

Use the [codec harness guide](../../tests/proof/codec_benchmark/README.md) for
complete paired runs and separate allocation builds. The
[storage guide](../guides/codegen.md#owned-nested-message-fields) explains how
to choose the application's profile. Keep parsing, full reads, partial reads
and encoding separate; a quick single-row probe cannot establish a ranking.

## Code generation and consumer builds

```sh
./scripts/codegen-bench.sh --case small
```

The [codegen harness](../../bench/codegen/README.md) explains comparator pins,
generation time, generated bytes, cold consumer builds and incremental builds.
Larger corpora and independent generators need the tools listed there.

## Check retained measurements

These commands verify the archived source hashes and recompute the retained
results; they do not run a new benchmark:

```sh
python3 docs/evidence/balanced-authority-storage-20261106/check.py
python3 docs/evidence/hosted-devloop-10d94697-20261106/check.py --negative-controls
python3 docs/evidence/hosted-devloop-20261106/check.py --negative-controls
python3 docs/evidence/rejected-medium-core-utf8-20261106/check.py
python3 docs/evidence/map-equality-20261105/check.py
python3 docs/evidence/byte-ownership-20261105/check.py
```

Each record's README explains its measured scope and how to collect new data.

## Read a result correctly

- Check the source, codec, payload, stream length and concurrency before comparing rows.
- Keep client and server CPU separate, and report failures alongside successful calls.
- Requested allocation bytes measure allocator traffic; RSS measures retained process memory.
- Keep shared-host diagnostics separate from controlled-host qualification.
- Preserve raw captures, unsuccessful attempts and losing workloads.
