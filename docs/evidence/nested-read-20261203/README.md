# Nested message reads with pbrs and Prost

For an application that visits every descendant of a depth-eight message,
the owned pbrs profile took 163.9 ns per decode and traversal, compared
with 481.7 ns for the default lazy profile on this host. Reading only the
root reversed the preference. The table uses the same input, generated
schema and Rust release profile for each implementation.

| Depth | Wire bytes | Fields read | pbrs default ns | pbrs owned ns | Prost ns |
|---:|---:|---|---:|---:|---:|
| 1 | 2 | Root | 17.5 | 14.0 | 9.5 |
| 1 | 2 | All | 17.4 | 13.8 | 9.4 |
| 4 | 14 | Root | 78.4 | 75.8 | 76.9 |
| 4 | 14 | All | 196.4 | 77.1 | 76.5 |
| 8 | 30 | Root | 107.3 | 161.0 | 178.0 |
| 8 | 30 | All | 481.7 | 163.9 | 173.0 |

The [consumer schema](../../../tests/proof/owned_messages/strict.proto)
defines a recursive child at field 2 and an int32 at field 1, matching
the survey's `cases.Node` wire layout. Values descend from the chosen depth
to 1. The probe passes the same borrowed slice to each decoder, observes
the returned owned message, reads its root or sums every scalar, then drops
it inside the timed loop. It verifies identical serialized bytes before timing
and checks each batch checksum. Each implementation occupies each of the three
execution positions twice per process. Each table entry is the median of 12
baseline samples of 300,000 decodes each, after a 4,096-decode warmup for
each sample.

The source was `bc4f20bc9f31e64478f8383adec60897328fe3db`, with Rust
1.100.0, protoc 35.1, Prost 0.14.4, the consumer's locked dependencies and
Cargo's default release profile. The host was a shared AMD EPYC 9V74 Linux
VM. All processes inherited affinity to CPU 4. The CPU cgroup reported zero
additional throttling events during the 15-second measurement. Timings include
host scheduling noise. The two depth-eight full-read medians for owned pbrs and
Prost are close enough to warrant replication before selecting between codecs.
These measurements cover nested decoding only. They provide no transport,
encoding or general codec ranking.

## Scratch generator result

The default generated parser creates a child wire window for validation,
then creates it again for storage. A scratch binding reused that window.
Four fresh processes ran in baseline / candidate / candidate / baseline
order. For each operation and codec, the ratio below compares matching
inner blocks in adjacent baseline and candidate processes.

| Default profile | Median candidate/baseline | Faster pairs out of 12 |
|---|---:|---:|
| Depth 4, root | 0.952 | 10 |
| Depth 4, all | 1.045 | 3 |
| Depth 8, root | 0.961 | 10 |
| Depth 8, all | 0.920 | 7 |

The depth-four full traversal regressed, and depth-eight full traversal
improved in only seven pairs. Depth-one control ratios ranged from 0.938
to 0.964 across implementations and operations even though no child window
was created. The runtime keeps its existing generator. Application teams
can select the [owned profile](../../guides/codegen.md#owned-nested-message-fields)
on known full-read paths today. For a generator change, repeat the experiment
on an independent host and include shared-input, duplicate-child merge and
forwarding cases.

[Sample rows](samples.csv) · [Summary checks](summary.py) ·
[Scratch binding diff](reuse-window.patch) ·
[Timed example](../../../tests/proof/owned_messages/examples/nested_read.rs)

## Reproduce

Use Linux, Rust 1.100.0 and protoc 35.1. Run from the repository root with
the measurement files present. The worktree pins the runtime and generator.
The only added source in that worktree is the probe. Cargo builds the
existing locked proof consumer in a fresh target directory. The patch
changes only the generated default-profile CompactNode merge, under that
temporary target, to borrow its child window for validation and move it into
the lazy child. It does not alter the owned or Prost source.

```sh
root=$PWD
evidence="$root/docs/evidence/nested-read-20261203"
work=$(mktemp -d)
git worktree add --detach "$work/source" bc4f20bc9f31e64478f8383adec60897328fe3db
proof="$work/source/tests/proof/owned_messages"
mkdir -p "$proof/examples" "$work/bin"
cp "$root/tests/proof/owned_messages/examples/nested_read.rs" "$proof/examples/"
export CARGO_TARGET_DIR="$work/target"
build() {
  cargo +1.100.0 build --release --locked --manifest-path "$proof/Cargo.toml" --example nested_read
}
build
cp "$CARGO_TARGET_DIR/release/examples/nested_read" "$work/bin/base"
generated=$(find "$CARGO_TARGET_DIR/release/build" -path '*/out/default/strict.rs')
patch "$generated" < "$evidence/reuse-window.patch"
build
cp "$CARGO_TARGET_DIR/release/examples/nested_read" "$work/bin/candidate"
cpu=$(python3 -c 'import os; print(max(os.sched_getaffinity(0)))')
python3 "$evidence/run.py" "$work/samples.csv" "$cpu" "$work/bin"
cp "$evidence/summary.py" "$work/summary.py"
python3 "$work/summary.py"
```
