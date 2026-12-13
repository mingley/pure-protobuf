# What does an inline repeated child cost?

**GN-04a · dev-loop · December 13, 2026** · [Field rename study](../README.md) ·
[Placement rules](../../../upb.md#layout-specialization)

**Reject the trial.** Keeping one repeated child inline saved a heap
request on several populated messages. Reading an empty
[`grpc.testing.ScenarioResult`](../../../../rpc-bench/proto/grpc/testing/control.proto)
then needed 80 simulated instructions instead of 51. This exceeds the
1% limit on primary control costs. The generator on `main` is unchanged.

## How can an empty message cost more?

The [trial patch](first.patch) reserves one slot for the lowest-numbered
repeated message field, ignoring maps and delimited fields. It replaces
the exact name check for `repeated_nested_message`. The sparse layout and
packed-field rules stay the same. The aim was to save at least 2% on
renamed children without moving a regression to a different schema.

`ScenarioResult` has six fields eligible for separate storage. Selecting
`client_stats` at tag 3 leaves five, so the generator places all six
inline. The Rust value grows from 48 to 88 bytes. Populating *only*
`server_stats` at tag 4 now saves the same allocation. Empty messages
make zero heap requests either way but have more fields to drop.

The ordinary-link profiles show [23,000 instructions](normal/base-empty.svg)
in the `ScenarioResult` destructor before and [46,000](normal/trial-empty.svg)
after, across 1,000 reads. This accounts for 23 of the 29 extra instructions
per operation. All 13 bundled files, including TestAllTypes, regenerated
byte-for-byte with the trial generator and pinned protoc 35.1. Testing
only those schemas would have missed the regression.

## What did the consumer do?

[Each timed operation](probe.rs) decodes the same slice into a fresh
generated Rust value, sums all populated scalar values and drops it.
Both peers re-encode the fixture exactly and read each other's output
before timing. A separate check adds unknown field 100 and requires pbrs
to preserve its bytes.

- `named` uses `repeated_nested_message`, `renamed` uses `readings_nested_message`.
  The suffix counts repeated `int64` siblings. The child field carries
  16 messages with IDs 1–16. `other` populates just the first sibling
  with 3, 5, 7 and 9. `both` populates both fields.
- `empty0` reads an empty scenario. `client1` and `server1` each
  populate one stats message. `workers2` includes both. The reader
  visits both lists and sums `time_elapsed`, with values 3 and 7 seconds.
  These are binding operations on gRPC's control schema. No RPC runs.

## Results against Prost 0.14.4

The two links agree on simulated instructions and heap requests per
operation. Signed columns give the trial's percentage change against
pbrs at `d22c80e`. Negative values mean less time. Ratios are Prost CPU
divided by pbrs CPU in the same executable. Above 1 favors pbrs.
Ranges cover four paired medians, two link layouts by two CPU windows.

| Input | Instructions | Heap calls | CPU change (%) | Wall change (%) | Prost/pbrs base | Prost/pbrs trial |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `named5` | 3713 → 3713 | 3 → 3 | -1.6 to +1.0 | -1.9 to +1.1 | 0.96–1.02 | 0.91–1.00 |
| `named6` | 3686 → 3686 | 3 → 3 | -1.9 to -0.1 | -1.9 to -0.2 | 0.95–1.08 | 0.95–1.49 |
| `renamed0` | 3654 → 3654 | 3 → 3 | -1.1 to +0.6 | -1.1 to +0.6 | 0.90–0.97 | 0.85–0.92 |
| `renamed5` | 3874 → 3713 | 4 → 3 | -4.4 to -2.2 | -4.4 to -2.0 | 0.91–1.01 | 0.91–0.97 |
| `renamed6` | 3878 → 3686 | 4 → 3 | -5.9 to -2.1 | -6.2 to -2.1 | 0.95–1.04 | 0.92–1.00 |
| `otherrenamed5` | 1233 → 1073 | 4 → 3 | +5.1 to +8.1 | +5.1 to +8.1 | 0.61–0.64 | 0.58–0.61 |
| `otherrenamed6` | 1237 → 1228 | 4 → 4 | +1.2 to +2.1 | +1.3 to +2.1 | 0.68–0.74 | 0.69–0.72 |
| `bothrenamed5` | 4804 → 4635 | 7 → 6 | -0.7 to +2.2 | -1.4 to +1.9 | 0.91–0.95 | 0.87–0.91 |
| `bothrenamed6` | 4808 → 4792 | 7 → 7 | -0.8 to +0.2 | -1.0 to +0.6 | 0.93–1.00 | 0.91–0.97 |
| `empty0` | 51 → 80 | 0 → 0 | +39.4 to +41.9 | +39.9 to +42.6 | 10.05–11.61 | 7.08–8.13 |
| `client1` | 835 → 697 | 3 → 2 | -19.5 to -13.3 | -19.5 to -14.5 | 1.17–1.21 | 1.34–1.47 |
| `server1` | 837 → 697 | 3 → 2 | -17.9 to -15.4 | -17.9 to -15.5 | 1.11–1.14 | 1.27–1.34 |
| `workers2` | 1422 → 1270 | 5 → 4 | -11.0 to -9.9 | -10.9 to -9.6 | 0.91–0.93 | 1.01–1.03 |

- On `renamed5` the trial reduced requested bytes from 864 to 816.
  See the [baseline](normal/base.svg) and [trial](normal/trial.svg)
  profiles. Reading only its sibling saved 48 bytes too, yet CPU time
  rose 5.1–8.1%. Instructions alone missed this trade-off.
- The empty scenario took 3.86–4.57 ns of CPU before and 5.46–6.32 ns
  after. Individual p50/p99 readings went from 20/31 to 30/31 ns.
  The clock alone measured 20/31 ns. Use the batch comparison for this
  short operation. On `workers2` the default link on CPU 4 recorded
  110/151 → 100/111 ns, while CPU 2 recorded 110/130 → 100/141 ns.
- Only the empty control reached 3× Prost CPU. Even with identical
  generated Prost source, the trial `named6` peer median varied from
  211 to 339 ns across builds and CPUs. Compare each link separately.
  These results cannot establish a general speedup.
- Generated pbrs Rust totaled 851,614 → 846,986 bytes, Prost 29,237
  in both builds. This counts the included modules. Inline size and
  heap requests do not measure retained memory.

The next test should separate moving a child into an existing layout
from eliminating the entire `Cold` group. Include empty parents on both
sides of the six-field threshold, mixed siblings and a case where
the previous inline child has a later tag. Keep the empty and sibling-only
costs visible alongside the populated wins.

## Replay locally

The [original experiment](../README.md#replay) describes the host, tools
and sample schedule. This run used the same locked proof crate and
measurement helpers at [`d22c80e`](https://github.com/mingley/pure-protobuf/tree/d22c80ed41d3afa06b07144b5b35465398d30c81).
The trial changes only `src/codegen/naming.rs` in a private tree.
[layout.json](layout.json) records executable and source hashes, wire
bytes, message sizes and sums. [Normal](normal/) and [shuffled](shuffled/)
captures include per-block times, instructions, allocator traces and
individual latency samples.

From the repository root, replay with Python 3.10+ and the standard
library. Use `protobuf==7.35.1` and protoc 35.1 for the independent
[Google readers](peers.py). Both verified ordered values and exact
bytes for all 13 inputs with and without the unknown field.

```bash
d="$PWD/docs/evidence/field-names-20261213/first-child"
python3 -B "$d/probe.py"
for backend in python upb; do
  PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=$backend python3 -B "$d/peers.py"
done
```

Reproduce the [stock comparator rejection](compare.txt) from the
archived run. The two JSON pairs use the short timing windows. The
export checks their cost counters against the separate snapshots.
Both comparisons should exit 1 and report only `empty0` as regressed.

```bash
out=$(mktemp -d)
python3 -B "$d/probe.py" --export "$out/reports"
for link in normal shuffled; do
  dir="$out/reports/$link"
  cargo run --locked --manifest-path bench/devloop/Cargo.toml --bin devloop -- \
    compare --baseline "$dir/base.json" --current "$dir/trial.json"
done
```

To rebuild, use the above `d` and a fresh Linux scratch directory.
The [build script](build.sh) needs GNU patch and access to the pinned
Git revision. Choose a second permitted CPU below the highest one.

```bash
scratch=$(mktemp -d)
(
  set -eu
  cd "$scratch"
  export CARGO_TARGET_DIR="$scratch/target"
  for rev in base trial; do
    bash "$d/build.sh" "$rev"
    bash "$d/snapshot.sh" "$rev"
  done
  REPEAT_CPU=2 bash "$d/capture.sh"
  python3 -B "$d/probe.py" --data "$scratch"
)
```

The short window uses 10,000 iterations for child reads and 50,000
otherwise. The second CPU uses four times as many. Each median uses
16 paired blocks. Timers include their own overhead. All 104 timing
binary allocator-call counts matched the counting builds. Counts
include reallocation. Simulated instructions use Callgrind windows
of 500 and 1,000 iterations. Neither syscall nor lock costs were measured.
