# Forwarding unknown fields after a scalar edit

[Forward a newer message](#keep-new-fields-when-forwarding-an-older-message) ·
[Populated fields](#when-unknown-fields-are-present) · [Next experiment](#next-experiment) ·
[Reproduce](#reproduce)

**PK-32j kept the existing runtime.** Moving unknown-field
loops out of generated code cut instructions for an edited three-byte
ID from 259 to 252. It did little for the time to return a new vector
(22.91 to 23.00 ns of CPU against 11.44 ns for Prost). Across changing
widths, that operation slowed from 23.38 to 24.60 ns, losing 15/18
pairs. In a second application with four linker placements, the trial
lost 117/144 wide owned pairs. It also lost every four- and eight-byte
reused write there, even though it won those cases in the larger driver.

The trial did help a message with 32 unknown varints. Returning a fresh
vector fell from 186.43 to 137.05 ns. The [patch](trial.patch) is
archived for further experiments. All trial results below are local
measurements and describe unshipped code.

## Keep new fields when forwarding an older message

If your service knows only `message Id { int64 id = 1; }`, parse the
binary payload, edit the existing message and serialize it. Creating
a new `Id` from its known fields would discard fields from newer peers.

```rust
use pbrs::{Parse, Serialize};

let input = std::fs::read("incoming.bin").unwrap();
let mut message = Id::parse(&input).unwrap();
message.set_id(16_384);
let bytes = message.serialize().unwrap();
assert_eq!(bytes.len(), message.serialized_len());
std::fs::write("outgoing.bin", bytes).unwrap();
```

Run the example from the repository root with Rust and `protoc` on
your path. The [script](forward.sh) builds a temporary Cargo consumer
through `pbrs::codegen::compile_protos` and checks both directions.

```bash
bash docs/evidence/unknown-encode-20261212/forward.sh
```

The newer schema adds a repeated varint, a group, fixed32, bytes and
fixed64. Google `protoc` 35.1 decoded all six fields after
the edit. The 32-byte input became 34 bytes and matched the newer
schema's serialization byte for byte. Both missing and mismatched group
end tags returned parse errors. This checks a specific binary round trip.
Parsing can normalize a non-minimal tag or varint and change field order.

## Where the work went

PK-32j tested one hypothesis. Most messages have no unknown fields.
If the generated code only checks whether the list is empty, there
is no need for every serializer to carry the full traversal loops.
The trial moved the two loops into shared functions in
[`UnknownFields`](../../../src/wire.rs). Both walk the same ordered
slice, including nested groups. The generated reader, writer, size
limit and cache invalidation logic were left alone.

[Previous pbrs](base.svg) · [Trial](candidate.svg) · [Prost](prost.svg)

For one edited three-byte integer, both implementations requested
four bytes once. In the Callgrind profiles, `malloc` and `free` took
38 and 65 instructions each per operation for both libraries. The
difference lay elsewhere. The generated pbrs `serialize` body used
56 instructions before and 50 after excluding callees. `write_to`
including its callees fell from 78 to 77, of which 43 went to encoding
the integer. The profiles cover 200,000 calls plus 64 warmups.

On this build `serialize` shrank from 367 to 317 bytes and `write_to`
from 358 to 347 bytes. The CPU driver's text section shrank by 864
bytes to 479,756. BSS grew by 864 bytes. No change in overall memory
use follows from those section sizes.

**Why the compiler hint matters.** In screening, forcing the size
check inline still saved seven instructions on owned output, but
reused output rose from 119 to 126. The compiler emitted an extra
call to the benchmark closure on the reused path. Outlining only
the size loop with a forced inline check also increased reused
instructions, to 127. Marking both loop bodies cold and checking for
the optional list directly left owned output at 256 and reused output
at 127. These three variants failed the primary gate. The full
comparison below lets the compiler decide whether to inline the size
check. The write check keeps its existing inline hint.

## How to read the results

These are **dev-loop** results from one Linux x86-64 AMD EPYC 9V74
VM with Rust 1.100.0, protoc 35.1, Valgrind 3.24.0 and Python 3.12.
The [generated Rust benchmark](../../../tests/proof/codec_benchmark/)
uses [one schema](../../../proto/codec_cases.proto), Prost 0.14.4,
thin LTO and one codegen unit. Both peers check lengths and bytes
outside the timed section and pass results through `black_box`. Prost
runs from the baseline executable. The control with populated unknown
fields compares the two pbrs builds because Prost discards unknowns.

The [94-case cost check](samples.json) uses one pinned CPU. Ir is the
change in Callgrind instructions from 1,024 to 2,048 iterations,
divided by 1,024. Two allocation samples of 1,024 iterations must
agree. The [baseline](before.json) was captured before editing.
No primary case increased instructions or changed its allocation
count or requested bytes. The targeted owned three-byte operation
fell by 2.70%, clearing the [2% instruction threshold](../../plan/world-class/README.md).

| Three-byte update | Base Ir | Trial Ir | Prost Ir | Calls / bytes on each side |
| --- | ---: | ---: | ---: | ---: |
| Ask for size | 24 | 24 | 16 | 0 / 0 |
| Write into a cleared vector | 119 | 113 | 93 | 0 / 0 |
| Return a fresh vector | 259 | 252 | 188 | 1 / 4 |

The Prost comparisons report median process CPU ns per operation over
all six peer orders on three logical CPUs. Each measurement
follows 64 warmups. **Wins** counts pairs where the trial took less CPU
than the base. **≥3×** counts pairs using at most one third of Prost's
CPU time. Ratios are medians of paired times, so dividing the displayed
medians can give a different value. Wall times are in the raw files.

## When unknown fields are present

This [standalone generated consumer](unknown.rs) changes a three-byte ID
after parsing one of four suffixes. `none` has no unknowns, `one` has
one varint, `many` repeats it 32 times and `groups` contains eight groups
with a varint each. The driver checks the final bytes and removes the
known ID by setting it to zero. Each of three logical CPUs ran four
alternating orders. Each timed block used 200,000 calls. Counts cover
only the update and requested operation. Both versions made identical
allocation requests. [Raw timings and counters](unknown.json)

The trial won all 12 owned and reused pairs for both larger suffixes.
For one unknown varint, sizing rose from 75 to 87 instructions and took
more CPU in every pair. The two builds also differ in how the compiler
inlines some calls. These figures apply to this separate driver.

| Operation | Unknowns | Base | Trial | Wins | Base Ir | Trial Ir | Calls / B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| size | none | 1.68 | 1.74 | 2/12 | 31 | 31 | 0 / 0 |
| size | one | 3.67 | 4.17 | 0/12 | 75 | 87 | 0 / 0 |
| size | many | 73.65 | 49.49 | 12/12 | 1098 | 955 | 0 / 0 |
| size | groups | 44.64 | 38.40 | 12/12 | 666 | 715 | 0 / 0 |
| owned | none | 22.01 | 22.19 | 5/12 | 285 | 275 | 1 / 4 |
| owned | one | 25.13 | 23.89 | 10/12 | 391 | 405 | 1 / 7 |
| owned | many | 186.43 | 137.05 | 12/12 | 3308 | 2671 | 1 / 100 |
| owned | groups | 120.38 | 98.72 | 12/12 | 1932 | 1863 | 1 / 36 |
| reused | none | 9.48 | 9.52 | 5/12 | 125 | 115 | 0 / 0 |
| reused | one | 13.95 | 13.81 | 8/12 | 231 | 245 | 0 / 0 |
| reused | many | 175.39 | 128.32 | 12/12 | 3145 | 2508 | 0 / 0 |
| reused | groups | 108.41 | 88.57 | 12/12 | 1769 | 1700 | 0 / 0 |

## Standalone writes with no unknowns

The [second writer](../varint-size-20261212/output.rs) ran with four
text section offsets spaced 16 bytes apart. Each of three logical CPUs
ran four rotations per offset, with 1,024 warmups followed by 600,000
writes. Here the unit is **wall ns per operation**. The reused vector
has 11 bytes of capacity at every width. The larger driver reserves
the exact capacity. The programs also differ in linking and surrounding
code. The controls show the results depend on the consumer without
isolating a single cause. [All 960 pairs](output.json)

| Bytes | Owned base | Trial | Wins | Reused base | Trial | Wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 25.62 | 25.20 | 31/48 | 8.87 | 8.90 | 21/48 |
| 2 | 23.99 | 23.93 | 23/48 | 8.88 | 8.87 | 25/48 |
| 3 | 22.54 | 22.51 | 21/48 | 9.51 | 9.57 | 26/48 |
| 4 | 22.99 | 23.00 | 17/48 | 9.48 | 11.17 | 0/48 |
| 5 | 22.65 | 22.55 | 23/48 | 9.73 | 9.79 | 22/48 |
| 6 | 22.19 | 22.29 | 23/48 | 9.79 | 9.89 | 21/48 |
| 7 | 22.39 | 22.33 | 24/48 | 10.01 | 10.13 | 22/48 |
| 8 | 23.09 | 23.66 | 11/48 | 9.60 | 11.31 | 0/48 |
| 9 | 22.88 | 23.39 | 9/48 | 9.53 | 9.48 | 25/48 |
| 10 | 22.89 | 23.56 | 7/48 | 9.49 | 9.53 | 23/48 |

## Generated operations against Prost

`setsize` updates a generated ID then asks for the encoded length.
`setbuffer` updates it and writes into a cleared vector. `scalar` updates
it and returns a new vector. `batch` edits the first of 256 packed IDs
then returns a new vector. **Before** means the source at
[`a59117c`](https://github.com/mingley/pure-protobuf/commit/a59117c01fdc5b55c3cd6245b04e6ce621c3fbe2).
**After** means the archived trial.

### Changing widths

The [driver](../scalar-encode-20261212/mixed.rs) cycles through the same
8,192 values for all peers. `short` covers one to three bytes, `wide`
eight to ten, and `all` one to ten. Reused writes improved in 15/18
pairs across all widths. Owned output fell further behind Prost.
[Raw data](mixed.json)

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setsize | short | 1.95 | 1.74 | 1.11 | 1.115× | 16/18 | 0.645× | 0/18 |
| setsize | wide | 1.97 | 1.94 | 1.11 | 1.024× | 14/18 | 0.576× | 0/18 |
| setsize | all | 1.93 | 1.93 | 1.12 | 1.037× | 13/18 | 0.602× | 0/18 |
| setbuffer | short | 10.23 | 9.93 | 9.21 | 1.031× | 11/18 | 0.942× | 0/18 |
| setbuffer | wide | 10.98 | 10.53 | 14.36 | 1.048× | 14/18 | 1.347× | 0/18 |
| setbuffer | all | 10.85 | 10.38 | 11.93 | 1.031× | 15/18 | 1.128× | 0/18 |
| scalar | short | 25.00 | 24.90 | 17.44 | 0.991× | 8/18 | 0.716× | 0/18 |
| scalar | wide | 22.68 | 23.58 | 17.58 | 0.958× | 3/18 | 0.738× | 0/18 |
| scalar | all | 23.38 | 24.60 | 17.83 | 0.971× | 3/18 | 0.742× | 0/18 |

### Fixed widths

The low bit changes on every edit. Input gives bytes per integer
excluding its tag. None of the edited scalar cases met 3× Prost. The
two-byte packed batch reached the target in 18/18 pairs, the one-byte
batch in 15/18. [Raw data](orders.json)

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setbuffer | 1 | 8.69 | 8.68 | 4.87 | 1.001× | 9/18 | 0.565× | 0/18 |
| setbuffer | 2 | 8.78 | 8.83 | 5.13 | 0.995× | 7/18 | 0.583× | 0/18 |
| setbuffer | 3 | 9.42 | 9.52 | 5.46 | 1.002× | 10/18 | 0.579× | 0/18 |
| setbuffer | 4 | 11.07 | 9.94 | 5.74 | 1.122× | 18/18 | 0.576× | 0/18 |
| setbuffer | 5 | 9.49 | 9.52 | 6.31 | 1.003× | 10/18 | 0.667× | 0/18 |
| setbuffer | 6 | 9.50 | 9.44 | 6.57 | 0.999× | 8/18 | 0.696× | 0/18 |
| setbuffer | 7 | 9.95 | 9.86 | 7.18 | 1.000× | 10/18 | 0.731× | 0/18 |
| setbuffer | 8 | 11.17 | 9.13 | 7.96 | 1.225× | 18/18 | 0.855× | 0/18 |
| setbuffer | 9 | 9.56 | 9.51 | 8.09 | 0.997× | 7/18 | 0.845× | 0/18 |
| setbuffer | 10 | 9.56 | 9.49 | 8.58 | 1.008× | 12/18 | 0.893× | 0/18 |
| scalar | 1 | 24.53 | 22.17 | 10.35 | 1.093× | 17/18 | 0.464× | 0/18 |
| scalar | 2 | 23.74 | 23.64 | 10.80 | 0.996× | 8/18 | 0.462× | 0/18 |
| scalar | 3 | 22.91 | 23.00 | 11.44 | 0.989× | 7/18 | 0.499× | 0/18 |
| scalar | 4 | 22.74 | 22.54 | 11.94 | 0.983× | 5/18 | 0.528× | 0/18 |
| scalar | 5 | 23.05 | 22.70 | 12.30 | 1.011× | 12/18 | 0.541× | 0/18 |
| scalar | 6 | 21.59 | 22.81 | 11.49 | 0.966× | 4/18 | 0.504× | 0/18 |
| scalar | 7 | 21.70 | 23.42 | 11.64 | 0.949× | 4/18 | 0.496× | 0/18 |
| scalar | 8 | 22.66 | 23.71 | 15.00 | 0.972× | 8/18 | 0.638× | 0/18 |
| scalar | 9 | 22.94 | 23.20 | 15.52 | 1.010× | 9/18 | 0.691× | 0/18 |
| scalar | 10 | 22.67 | 23.81 | 16.10 | 0.936× | 2/18 | 0.676× | 0/18 |
| batch | 1 | 277.8 | 276.9 | 911.8 | 1.004× | 11/18 | 3.277× | 15/18 |
| batch | 2 | 300.2 | 300.4 | 1,044.0 | 0.997× | 7/18 | 3.469× | 18/18 |
| batch | 3 | 960.9 | 947.5 | 1,125.4 | 1.005× | 12/18 | 1.176× | 0/18 |
| batch | 4 | 962.1 | 958.1 | 1,054.0 | 1.005× | 13/18 | 1.107× | 0/18 |
| batch | 5 | 1,062.0 | 1,061.9 | 1,213.5 | 0.998× | 9/18 | 1.136× | 0/18 |
| batch | 6 | 1,129.0 | 1,130.2 | 1,363.3 | 0.998× | 7/18 | 1.203× | 0/18 |
| batch | 7 | 1,206.0 | 1,215.1 | 1,498.9 | 1.003× | 10/18 | 1.245× | 0/18 |
| batch | 8 | 917.0 | 917.4 | 1,624.3 | 1.001× | 9/18 | 1.775× | 0/18 |
| batch | 9 | 920.3 | 989.0 | 1,781.2 | 0.933× | 1/18 | 1.799× | 0/18 |
| batch | 10 | 937.8 | 934.8 | 1,914.3 | 0.997× | 8/18 | 2.052× | 0/18 |
| setsize | 1 | 1.66 | 1.65 | 1.12 | 1.001× | 10/18 | 0.675× | 0/18 |
| setsize | 2 | 1.44 | 1.27 | 1.11 | 1.001× | 9/18 | 0.885× | 0/18 |
| setsize | 3 | 1.22 | 1.66 | 1.11 | 0.995× | 8/18 | 0.704× | 0/18 |
| setsize | 4 | 1.65 | 1.65 | 1.12 | 0.997× | 8/18 | 0.677× | 0/18 |
| setsize | 5 | 1.66 | 1.67 | 1.11 | 1.000× | 9/18 | 0.676× | 0/18 |
| setsize | 6 | 1.66 | 1.65 | 1.12 | 1.001× | 9/18 | 0.690× | 0/18 |
| setsize | 7 | 1.26 | 1.66 | 1.11 | 0.981× | 5/18 | 0.669× | 0/18 |
| setsize | 8 | 1.65 | 1.66 | 1.11 | 0.997× | 8/18 | 0.698× | 0/18 |
| setsize | 9 | 1.50 | 1.22 | 1.11 | 1.001× | 10/18 | 0.906× | 0/18 |
| setsize | 10 | 1.26 | 1.52 | 1.12 | 1.001× | 9/18 | 0.788× | 0/18 |

### Controls

`buffer` and `owned` use unchanged scalars. `name` and `map` vary string
length. Other inputs count packed integers. `widths` cycles through
widths, `emit` edits a mixed list, `negative` edits negative IDs and
`first` includes parsing. `warm` can reuse previously encoded data.
The [1,820 packed allocation checks](sweep.json) matched the base.

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| buffer | 1 | 7.81 | 8.02 | 3.92 | 0.986× | 6/18 | 0.503× | 0/18 |
| buffer | 2 | 7.96 | 7.95 | 4.45 | 1.000× | 9/18 | 0.572× | 0/18 |
| buffer | 3 | 8.33 | 8.56 | 4.98 | 0.996× | 8/18 | 0.584× | 0/18 |
| buffer | 4 | 8.45 | 8.50 | 4.39 | 0.999× | 7/18 | 0.519× | 0/18 |
| buffer | 7 | 9.11 | 8.94 | 5.81 | 1.016× | 14/18 | 0.652× | 0/18 |
| buffer | 8 | 8.52 | 8.54 | 6.48 | 0.996× | 8/18 | 0.762× | 0/18 |
| buffer | 10 | 8.61 | 8.49 | 7.55 | 1.002× | 12/18 | 0.898× | 0/18 |
| owned | 1 | 20.34 | 19.06 | 9.73 | 1.056× | 17/18 | 0.509× | 0/18 |
| owned | 2 | 19.98 | 19.82 | 10.14 | 1.011× | 16/18 | 0.512× | 0/18 |
| owned | 3 | 20.62 | 20.88 | 10.20 | 0.986× | 3/18 | 0.492× | 0/18 |
| owned | 4 | 20.71 | 21.28 | 10.46 | 0.984× | 3/18 | 0.495× | 0/18 |
| owned | 7 | 20.59 | 21.24 | 11.72 | 0.974× | 3/18 | 0.565× | 0/18 |
| owned | 8 | 20.75 | 20.56 | 15.12 | 1.016× | 13/18 | 0.740× | 0/18 |
| owned | 10 | 20.79 | 20.86 | 16.15 | 1.010× | 10/18 | 0.784× | 0/18 |
| name | 1 | 20.16 | 20.15 | 20.47 | 0.991× | 7/18 | 1.002× | 0/18 |
| name | 16384 | 221.17 | 221.50 | 214.23 | 1.005× | 9/18 | 0.979× | 0/18 |
| map | 16384 | 252.20 | 255.57 | 250.29 | 0.973× | 3/18 | 0.966× | 0/18 |
| widths | 256 | 892.0 | 902.8 | 1,282.7 | 0.990× | 6/18 | 1.420× | 0/18 |
| emit | 64 | 175.59 | 182.91 | 267.14 | 0.951× | 3/18 | 1.469× | 0/18 |
| negative | 256 | 932.3 | 924.1 | 1,915.4 | 1.002× | 11/18 | 2.070× | 0/18 |
| first | 64 | 525.14 | 526.22 | 546.04 | 0.995× | 8/18 | 1.042× | 0/18 |
| warm | 64 | 20.88 | 20.94 | 268.06 | 0.997× | 7/18 | 12.743× | 18/18 |

## Next experiment

Use a scratch build of the [generator](../../../src/codegen/parse.rs)
to test an inline hint on `write_to` for a message with one integer.
Confirm in the profile whether the separate call disappears and how
much work remains besides the varint and allocator. Require the same
instruction and allocation gates and an improvement on owned edits
across both drivers. Keep populated unknowns, exact slices, generated
code size, changing widths and unchanged messages as controls. Check
ownership of GN-02 before changing the generator.

Measure a separate change to traversal for populated lists only if
it can preserve the single-unknown case. Do not use a run with
discarded fields as the baseline.

## Reproduce

Replay the tables on Python 3.10 or newer. No Rust build or GitHub
Actions job is needed to check archived timings and counters. The
`samples` command checks the instruction and allocation gate. The
end-to-end timings above explain why passing it was insufficient.

```bash
repo=$PWD
proof=$repo/docs/evidence/unknown-encode-20261212
for part in before samples orders mixed sweep output; do
  python3 -B "$proof/edits.py" "$part" || exit 1
done
python3 -B "$proof/unknown.py"
```

For a fresh local run use at least three available Linux CPUs, GNU
binutils and a linker accepting `--section-start`. The archived run
reused the [previous build](../varint-size-20261212/README.md)
after matching the exported sources. Only `src/wire.rs` differed
between the two runtime trees. Binary hashes may change with paths
or toolchain. Create a temporary Git index for the trial. The
checkout stays unchanged.

```bash
base=a59117c01fdc5b55c3cd6245b04e6ce621c3fbe2
scratch=$(mktemp -d)
trial=$(
  set -eu
  export GIT_INDEX_FILE="$scratch/index"
  git read-tree "$base"
  git apply --cached --unidiff-zero "$proof/trial.patch"
  git write-tree
)
previous=$proof/../varint-writes-20261212
(
  set -eu
  test "$trial" = b0b8bb52a52ff2fe73e7441d2c91fba82b2f0444
  cd "$scratch"
  bash "$previous/build.sh" "$repo" base "$base"
  python3 -B "$proof/edits.py" before --run
  bash "$previous/build.sh" "$repo" candidate "$trial"
  bash "$proof/../scalar-encode-20261212/mixed.sh"
  for part in samples orders mixed sweep; do
    python3 -B "$proof/edits.py" "$part" --run
  done
  size base.cpu candidate.cpu
  for name in base candidate prost; do
    bin=$name
    peer=pbrs
    if [ "$name" = prost ]; then bin=base; peer=prost; fi
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="$name.flame" \
      "./$bin.cpu" "$peer" scalar 3 200000
    callgrind_annotate --auto=no --inclusive=no --threshold=100 "$name.flame" > "$name.txt"
  done
)
```

Build the standalone [writer](../varint-size-20261212/output.rs)
at each placement and reuse its generated `Id` for the two pbrs
[unknown-field probes](unknown.sh). These use `rustc -O` and the same
allocator counter and CPU clock as the larger driver.

```bash
(
  set -eu
  libc=$(find "$scratch/target/release" -name 'liblibc-*.rlib' -print -quit)
  test -n "$libc"
  mkdir "$scratch/standalone"
  cd "$scratch/standalone"
  for side in base candidate; do
    rev=$base
    tree="$scratch/tree-$side"
    git -C "$repo" worktree add --detach "$tree" "$base"
    if [ "$side" = candidate ]; then
      rev=$trial
      git -C "$tree" apply --unidiff-zero "$proof/trial.patch"
    fi
    mkdir "$side"
    (
      cd "$side"
      bash "$previous/layout.sh" "$tree" "$rev" "$proof/../varint-size-20261212/output.rs"
      bash "$proof/unknown.sh" "$tree" "$libc"
    )
    if [ "$side" = candidate ]; then
      git -C "$tree" apply -R --unidiff-zero "$proof/trial.patch"
    fi
    git -C "$repo" worktree remove "$tree"
  done
  python3 -B "$proof/edits.py" output --run
  python3 -B "$proof/unknown.py" --run
)
```

[Regression tests](https://github.com/mingley/pure-protobuf/commit/eefcd52e05e3e60f21d0c9aad8b8f094f56be598)
cover edits around a group, repeated unknowns and retained empty lists.
Both source trees passed the first command below. The remaining commands
ran on the unchanged runtime. Its [previous conformance evidence](../varint-size-20261212/conformance.json)
covers Edition 2023. The trial did not undergo full conformance or
release qualification. Neither application measures latency percentiles,
gRPC endpoints, a direct C/C++ kernel or other architectures.

```bash
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel --test google_shared --test extensions
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo clippy --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel --test extensions -- -D warnings
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
```
