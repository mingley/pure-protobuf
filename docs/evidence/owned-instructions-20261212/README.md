# Why does an edited integer cost more to serialize?

For a generated `Id` with one three-byte `int64` and a one-byte tag,
`message.serialize()?` used **266 instructions** per edit against 193 for
Prost's `encode_to_vec`. Both returned a fresh four-byte vector.
The writer accounted for 28 of the 73 extra instructions. The largest
single difference outside the writer was **16 instructions** to call,
enter and return from a separate function. A second consumer showed the
same difference.

[Buffer ownership guide](../owned-writer-20261212/README.md) ·
[Run the comparison](#replay) · [Next experiment](#next-experiment)

## Where the instructions went

These are local **dev-loop** counts on Linux x86-64 at
[`f041d1b`](https://github.com/mingley/pure-protobuf/commit/f041d1b13a88698f42d6ec3045a4bcafd90a6bef).
Each cell shows pbrs / Prost 0.14.4. Read down each column for a complete
operation. Instruction counts do not predict elapsed time or RPC latency.

| Instructions per edit | Direct | Caller-sized | Second consumer |
| --- | ---: | ---: | ---: |
| Input, loop and measurement | 14 / 13 | 15 / 15 | 7 / 8 |
| Field store and cache invalidation | 2 / 0 | 2 / 1 | 2 / 2 |
| Function arguments, stack, saved registers and return | 16 / 0 | 20 / 15 | 16 / 0 |
| Length, cached size and unknown-field checks | 20 / 9 | 22 / 9 | 20 / 9 |
| Reserve, initialize the vector and call its writer | 17 / 10 | 17 / 10 | 17 / 11 |
| Size limit and result checks | 4 / 0 | 2 / 0 | 4 / 0 |
| Move the vector to its caller and measurement sink | 8 / 4 | 8 / 8 | 8 / 6 |
| Drop the vector, excluding `free` | 4 / 4 | 4 / 4 | 4 / 4 |
| **Subtotal outside writer and allocator** | **85 / 40** | **90 / 62** | **78 / 40** |
| Writer including the tag | 78 / 50 | 78 / 50 | 78 / 45 |
| `malloc` and `free` | 103 / 103 | 103 / 103 | 103 / 103 |
| **Total** | **266 / 193** | **271 / 215** | **259 / 188** |

- [Direct and caller-sized](../owned-writer-20261212/choices.rs) cycle
  through the same 1,024 values. Before measurement both implementations
  must agree on lengths and bytes. Direct Prost keeps the edited value in
  a register. The zero records no separate field store. Caller-sized uses
  the public length method, `Vec::with_capacity` and `encode` on both sides.
  In this build that puts a closure call in both loops.
- The [second consumer](../long-varint-20261212/widths.rs) toggles the low
  bit at the same width. Its Prost writer inlines the tag store, so listing
  row 24 counts toward the writer alongside 44 varint instructions.
- Native direct serialization checks the actual output length and unwraps
  the result. Each takes two instructions. The input has no unknown
  fields. These instruction counts apply only to this valid input.
  The comparison keeps pbrs size limits and cache semantics intact.
- Both implementations requested [one allocation of four bytes per edit](allocations.csv)
  in two runs of 1,024 edits using separate counting builds. In the profiled
  builds `malloc` accounted for 38 instructions and `free` for 65.

## Rejected change

The [private patch](slot.patch) created the `Ok(Vec)` before writing into
it. We expected this to avoid the copy into the return slot. The successful
path still moved the vector twice in both consumers. Both direct counts
and the allocation counts were unchanged. The trial missed the 2% reduction
required for a dev-loop win and stopped before timing or shipping gates.
The production serializer is unchanged.

[Before](stock.svg) · [Trial](slot.svg) · [Profiles and binary hashes](results.json).
The flamegraphs include startup and warmup for 200,000 edits. The table
subtracts runs of 102,400 and 204,800 edits to remove fixed costs. The
largest unassigned remainder was 22 instructions across 102,400 edits.
The compact records cover the [original binaries](../owned-writer-20261212/README.md),
a fresh build and the private patch.

## Replay

Print the archived results with `python3 -B docs/evidence/owned-instructions-20261212/profile.py`.
To build from the pinned source, run the following from the repository root
using Bash, Python 3.12, Rust 1.100.0, protoc 35.1, GNU objdump and Valgrind 3.24.0.
The release profile uses thin LTO and one codegen unit.

```bash
set -euo pipefail
repo=$PWD
ev=$repo/docs/evidence/owned-instructions-20261212
work=$(mktemp -d)
echo "$work"
cd "$work"
bash "$ev/../varint-writes-20261212/build.sh" "$repo" base f041d1b13a88698f42d6ec3045a4bcafd90a6bef > build.log
bash "$ev/../owned-writer-20261212/choices.sh"
python3 -B "$ev/profile.py" --run ./choices.cpu ./base.cpu stock
for peer in pbrs prost; do
    ./choices.alloc "$peer" direct three 1024
    ./choices.alloc "$peer" sized three 1024
    ./base.alloc "$peer" scalar 3 1024
done
```

The first line printed by the Bash block gives the temporary directory. It leaves
traces, `results.json` and numbered `*.txt` listings there under `stock/`.
Each allocation row should end with `1024,4096`. To try the private
change once, continue in the same shell. The patch applies only to the
temporary source export.

```bash
(
    set -euo pipefail
    cd "$work"
    (cd base && git apply --no-index "$ev/slot.patch")
    export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3
    export CARGO_PROFILE_RELEASE_DEBUG=1
    cargo build --locked --release --bins --manifest-path base/tests/proof/codec_benchmark/Cargo.toml
    python3 -B "$ev/profile.py" --run target/release/choices target/release/pbrs-codec-proof slot
)
```

[The profiler](profile.py) reads Callgrind instruction addresses, counts
callee costs once and uses objdump to list the remaining instructions in
address order. The [reviewed listings](listings.txt)
show the first instruction number and role on each line. A vertical bar
separates instructions. For instance, entries 30–36 and 80–85 in `pbrs-direct.txt` save and
restore registers and the stack. Entries 16–18 prepare and call the function.
For the direct comparison, instruction 29 is an extra loop jump in the
pbrs driver. The profiler normalizes relocation addresses and checks the
signature before applying these labels. If it changes, inspect the new
listing and assign fresh labels.

## Next experiment

Isolate the size calculation. Try moving only the unknown-field length
traversal out of the generated size path, keeping the writer fixed.
Check the call frame and allocation setup again in both consumers.
[Moving both loops](../unknown-encode-20261212/README.md) previously lost
on changing widths. Require paired CPU and wall measurements on short
unchanged messages, edited mixed widths and populated unknowns before
promoting a change. Retain byte equality, validation and reuse checks.
