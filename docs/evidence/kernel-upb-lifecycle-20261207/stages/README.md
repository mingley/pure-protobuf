# Where the six-scalar kernel decode spends CPU

Creating and dropping the empty six-field message accounted for **41–52%**
of the pbrs versus C upb CPU gap across four captures. The current Rust
kernel made five heap requests for that operation. C upb made one. Filling
all six fields added CPU on both kernels without adding heap requests.
Both per-message storage and processing the populated wire merit further
investigation.

The frozen package used `9b3b3377510308e7a9838d18788765a36aaaaf6b`.
The current-source capture used `23a18100a229b6b1d7bae2bee8b55adcd7c20e96`,
including the implicit-presence and packing fixes. Each cell below is
median process CPU in ns per operation, **pbrs / direct C upb**. Each
process took eight paired samples of 200,000 operations per implementation
and stage, after separate warmups. Stage order rotated across pairs and
the first implementation alternated. The six-field input, actual parsers,
required checks, C archive and host are described in the [original probe](../README.md).

| Stage | Frozen A | Current A | Frozen B | Current B |
| --- | ---: | ---: | ---: | ---: |
| Create and drop the zero-field `Empty` type | 42.67 / 18.87 | 44.09 / 18.71 | 57.59 / 19.09 | 43.69 / 19.28 |
| Create and drop the six-field `Scalars` type | 60.94 / 19.08 | 61.59 / 18.84 | 72.20 / 18.85 | 69.20 / 19.47 |
| Parse empty wire into `Scalars` | 78.18 / 36.96 | 77.62 / 36.05 | 88.02 / 35.69 | 84.76 / 37.09 |
| Parse two bytes with field 1 `id=7` | 92.12 / 43.49 | 93.70 / 42.43 | 99.80 / 42.24 | 102.03 / 43.18 |
| Parse two bytes with field 5 `ts=7` | 93.25 / 42.99 | 96.03 / 43.21 | 101.37 / 42.07 | 98.38 / 43.35 |
| Parse the 23-byte populated `Scalars` message | 186.90 / 86.47 | 185.49 / 86.55 | 186.26 / 84.13 | 194.60 / 89.67 |

The construction share divides the Rust-minus-C construction gap by the
full parse gap within each pair, then takes the median. The four values
were 41.5%, 42.2%, 52.4% and 45.7%, in table order. The median
additional gap for full versus empty wire was 49.9–60.1 ns. These stage
differences include interactions between construction, traversal and
destruction. Instruction-level attribution requires separate profiling.

Fields 1 and 5 are both int64 and their fixtures differ only in the tag
byte. The median difference between their Rust-minus-C gaps ranged from
−0.31 to +1.89 ns, with mixed signs among pairs. A previous checked
dense-index candidate also regressed a 100-fragment control by 2.95%.
[Earlier lookup screen](../../efficiency-20261027/README.md#rejected-parser-lookup)

All four processes ran on CPU 4 of the shared AMD host. Compilers were active
on other cores during the collection window. CPU scheduling was coordinated
with the other timing probes and the cgroup recorded zero extra throttling
events in each process. Exact percentages varied between runs. Comparing
the Rust revisions directly requires its own interleaved A/B run.
[Frozen A](frozen-a.csv) · [Current A](current-a.csv) ·
[Frozen B](frozen-b.csv) · [Current B](current-b.csv) · [Cgroup observations](cgroup.csv)

## Heap requests on the current source

| Operation | Rust requests / requested bytes / frees | C requests / requested bytes / frees |
| --- | ---: | ---: |
| Create and drop `Empty` | 3 / 240 / 3 | 1 / 360 / 1 |
| Create and drop `Scalars` | 5 / 342 / 5 | 1 / 360 / 1 |
| Any measured `Scalars` parse | 5 / 342 / 5 | 1 / 360 / 1 |

A separate untimed binary counted Rust global alloc, zeroed alloc and
realloc requests through `System`. The C probe wrapped `upb_alloc_global.func`
only during the measured batch, counted requests and frees, and immediately
delegated to the original allocator. Both batches of 256 and 512 operations
gave the same per-operation counts. Requested sizes measure allocator input;
retained memory, usable allocation sizes and peak RSS require other probes.
The Rust arena allocates field-slot and presence vectors sized by the
MiniTable's field count. The C arena serviced these scalar messages from
one block. [Raw counts](allocations.csv) · [Rust counter](meter.rs) · [C counter](meter.c)

## Replay

From the repository root, check the retained CPU rows and allocation counts.

```sh
stages=docs/evidence/kernel-upb-lifecycle-20261207/stages
for series in frozen-a current-a frozen-b current-b; do
  python3 "$stages/summary.py" "$stages/$series.csv"
done
python3 "$stages/check_counts.py" "$stages/allocations.csv"
```

Use the Linux toolchain, frozen crate and C archive from the
[parent reproduction instructions](../README.md#replay-locally).
`run.sh` uses the original generator output and consumer lock, applies
the [stage probe changes](stage-probe.patch), builds the frozen and
current-source binaries, verifies every typed value and exact encoded
output, and builds the allocator counter separately. Pass `verify` as
the last argument to run the checks and allocation batches without timing.

```sh
work=$(mktemp -d)
bash "$stages/run.sh" "$PWD" "$crate" "$carchive" "$work" "$cpu"
```

[Two arena storage experiments](../first-message/README.md) compares the
first-message slot and linked-node alternatives on flat and recursive
generated messages, with direct C upb and allocator controls.
