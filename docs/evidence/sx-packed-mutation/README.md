# Writing a packed field after its first edit

The [runtime change](https://github.com/mingley/pure-protobuf/commit/384891a82e2ce8b4875ab9c2526795db443a93a2) matches the measured patch.

PK-14x · December 16, 2026 · [Baseline 48b547a](https://github.com/mingley/pure-protobuf/tree/48b547a870329456ea03ed4de6dc6f72e0dbae05) · [Previous experiment](../sx-packed-edit/README.md) · [SX results](../../benchmarks/README.md#sx-workloads)

**The first write after an append took 5.19% less median elapsed time
for a slice and 4.91% less for shared input.** It improved in all 24
paired blocks for both input types on this host. The complete operation
including clone, append, write and drop remained slower than Prost on
paired CPU time. The standard SX benchmark does not edit these lists.

## Where the work changes

The generated `counts_mut()` hands the caller a `RepeatedMut` before
it knows whether the caller will replace a value or append one.
Speculatively reserving room for another value [slowed ordinary
clones](../sx-packed-edit/README.md). This [trial](edit.patch) waits
until writing a modified list of `uint32` values. The existing encoder
knows the new element count and examines up to eight values to get a
lower bound on encoded bytes. When that bound exceeds eight and the
output has zero capacity, the trial constructs a vector directly with
the same power-of-two capacity as before.

All 53 [generated input and operation combinations](../sx-packed-copy/probe.patch)
made the same allocation requests for both pbrs builds. In 51 of 53
cases, total simulated instructions also matched. For the other two,
the driver copies a fully read SX Large message, appends 42 to every
record's counts, serializes to fresh output and drops the copy.
Instructions fell 2.17% on both slice and shared inputs. The unchanged
baseline and Prost profiles matched the preceding study byte for byte.

### Isolated stages

[The stage driver](stages.patch) prepares the same source and copy
outside each operation's measurement. The clone stays alive after the
clone measurement. Append changes all 1,000 records. Write includes
dropping the fresh output buffer. Drop releases the edited copy after
its first write. Source ownership lasts until after each measurement.
These independent stage totals may differ from a combined run.

| Shared input | Baseline Ir | Trial Ir | Prost 0.14.6 Ir | pbrs requests | Prost requests |
| --- | ---: | ---: | ---: | ---: | ---: |
| Clone | 1,056,049 | 1,056,049 | 726,289 | 4,003 | 3,003 |
| Append | 496,296 | 496,296 | 435,109 | 1,000 | 1,000 |
| First edited write | 1,163,425 | 1,091,298 | 1,412,012 | 1,014 | 1 |
| Drop edited copy | 661,700 | 661,700 | 573,011 | 0 | 0 |
| Combined | 3,325,760 | 3,253,633 | 3,108,183 | 6,017 | 4,004 |

Callgrind Ir counts simulated instructions per operation. On the first
edited write these fell 6.20% on shared input and 6.12% on slice input.
The combined operation still requested 630,281 B with pbrs and
366,531 B with Prost. Both pbrs builds passed the [public consumer
checks](../sx-packed-copy/values.rs) for independent edits, canonical
wire reuse, narrowing, fixed-width merge, owner release and a `Send`
element without `Sync`.

The [before](base-large-shared-stage-write.svg) and [after](trial-large-shared-stage-write.svg)
profiles place the 72,127-instruction difference inside the unsigned
encoder. The trial still makes the same allocation requests. It avoids
the general growth path when constructing the initial buffer.

### Width and destination controls

The [second driver](../sx-record-edit/edit.rs) appends 99 to a parsed
message and uses an empty output vector for both libraries.
[All 23 cases](widths/base.json) had identical pbrs allocation counts
and requested bytes. [The trial](widths/trial.json) reduced simulated
instructions in six cases, including the first edited write on a
slice (5.96%) and on shared input (5.91%). On a full parse, read,
append, write and drop the reductions were 1.33% and 1.34%. Mixed
widths improved 1.38%, and a single long list improved 0.02%.
Other counts matched, including cached writes, short one-byte values,
signed input and a prefilled unsigned destination. With fresh empty
output, [Prost](widths/prost.json) used 14 requests for the first
edited write compared with 1,014 for pbrs.

## Paired timings

The [raw measurements](pairs.jsonl) cover every permutation of four
arms. Each block runs the unchanged executable twice, the trial once
and Prost once. Each process measures 37 operations, including the
first, on CPU 3 of a Linux x86-64 host. Cgroup throttle counters were
unchanged. These are fresh processes on a shared machine. No
independent host or tail latency qualification was performed.

| Operation | Input | CPU change | CPU wins | Elapsed p50 change | Elapsed wins | Prost / trial CPU |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Clone and drop | Slice | +0.62% | 10/24 | +0.29% | 9/24 | 0.848× |
| Clone and drop | Shared | −0.38% | 13/24 | +0.15% | 11/24 | 0.781× |
| First edited write | Slice | −5.38% | 21/24 | −5.19% | 24/24 | 1.416× |
| First edited write | Shared | −5.09% | 20/24 | −4.91% | 24/24 | 1.419× |
| Combined | Slice | −2.18% | 21/24 | −2.28% | 22/24 | 0.982× |
| Combined | Shared | −2.42% | 15/24 | −1.56% | 20/24 | 0.969× |

Changes and wins compare the trial with the mean of the two baseline
measurements per block. The table gives medians of paired percentages
and ratios. Median absolute differences between baseline CPU readings
were 2.22% on the combined slice operation and 2.46% on shared input.
Both are as large as the CPU changes. For the isolated write on shared
input the difference was 4.94%. Elapsed p50 had less variation across
repeated baselines, 0.94% and 1.19% for the isolated writes. A longer
run on an independent host should check the CPU effect.

The clone driver gives both libraries fresh output. It calls pbrs
`encode` on an empty vector and Prost `encode_to_vec`, which reserves
from the computed message size. The [separate width driver](../sx-record-edit/edit.rs)
checks a fresh empty destination for both. Keep this choice visible
when interpreting the write allocation difference.

## Reproduce

The [53-case](sx-trial.jsonl) and [stage](stages/sx-trial.jsonl)
files record the workload, mode, allocation requests and bytes over
four operations, then total, packed clone and clone allocator
instructions over eight operations. The [width records](widths.py) give per-operation
counts. Each [timing block](timing.py) records its order and, for
each arm, total process CPU ns, median elapsed ns, p99 elapsed ns,
batch size and sample count. The first and last lines give CPU affinity
and cgroup throttle counters. With 37 samples the recorded p99 is
just the maximum. Use Python 3.11+ from the repository root.

```bash
d=docs/evidence/sx-packed-mutation
prev=docs/evidence/sx-packed-copy
python3 -B "$prev/sx_cost.py" "$d"
python3 -B "$d/profile.py" "$d/stages"
python3 -B "$d/widths.py" "$d/widths"
python3 -B "$d/test_timing.py"
python3 -B "$d/timing.py" "$d"
for role in base prost; do
    cmp "$d/sx-$role.jsonl" "$d/../sx-packed-edit/sx-$role.jsonl"
done
```

Use Linux x86-64 with cgroup v2, Rust 1.100.0, protoc 35.1, Valgrind
3.24 and locked dependencies cached. Set `SX_GRPC_DIR` per the
[SX instructions](../../../bench/sx/README.md). The generated consumer
uses the release profile with fat LTO, optimization level 3 and one
codegen unit. All runs pin the same source and apply only the
[encoder change](edit.patch) to the trial library. The
[original](base.sha256), [trial](trial.sha256),
[stage](stage-trial.sha256) and [width](widths/trial.sha256)
hashes identify the binaries, lockfiles and driver sources. The
commands change only temporary copies.

```bash
set -euo pipefail
d=docs/evidence/sx-packed-mutation
prev=docs/evidence/sx-packed-copy
out=$(mktemp -d)
cpu=3
for arm in base trial; do
    taskset -c "$cpu" bash "$d/sx.sh" "$out" "$arm"
done
for role in base prost trial; do
    taskset -c "$cpu" python3 -B "$prev/sx_cost.py" "$out" "$role"
done
(cd "$out" && sha256sum -c trial.sha256)
taskset -c "$cpu" bash "$prev/values.sh" "$out"
taskset -c "$cpu" bash "$d/stages.sh" "$out"
(cd "$out" && sha256sum -c stage-base.sha256)
taskset -c "$cpu" bash "$prev/values.sh" "$out"
taskset -c "$cpu" bash "$d/profile.sh" "$out"
taskset -c "$cpu" bash "$d/widths.sh" "$out"
python3 -B "$prev/sx_cost.py" "$out"
taskset -c "$cpu" python3 -B "$d/timing.py" "$out" measure
```
