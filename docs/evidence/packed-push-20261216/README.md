# Pushing the first packed ID

**PK-14q · local experiment · December 16, 2026.** A generated
`Ids::new()`, `ids_mut().push(1)` and drop used **390 instructions**
with [the patch](fresh.patch), down 4.88% from 410 on
[`5dda141`](https://github.com/mingley/pure-protobuf/commit/5dda141618931513edd161b4017a2841d847e750).
Both builds requested 136 bytes in two allocations. The separate
[range setter](../packed-setter-20261216/README.md) used 380 instructions
for 16 constant IDs in each build.

[The 16-block comparison](paired.csv.gz) measured 26.99 ns before the
change and 24.10 ns after it. The new build won all 16 pairs on process
CPU. Prost 0.14.4 still led at **20.11 ns**. The paired CPU speedups are
**1.131× base** and **0.853× Prost**. Times are medians. Speedups use
the median of ratios within each block.

## Controls

The [longer run](controls.json) uses six times as many iterations and
rotates all six orders of two runs of the same baseline binary and one
candidate. Each of 24 blocks compares the candidate with the mean of
its two baseline times. The first push used 12.03% less CPU and elapsed
time, winning 22/24 blocks on both clocks. Median CPU times were 27.36
and 27.46 ns for the two baselines and 24.50 ns for the candidate.

The short comparison showed 1.23% more CPU for the constant range
setter at 16 IDs and 1.12% more elapsed time for cached serialization.
Both differences were under 1% in the longer run. Parsing two 8-ID
segments took 1.54% more CPU and elapsed time in that run. The two
baseline runs differed by 1.44% on CPU and 1.04% on elapsed time.
The read controls ran faster despite identical instruction counts.
Code placement can affect these results. The first mutable borrow
is the only operation targeted here.

### Rechecking the slower controls

The [extended run](longer/controls.json) used twelve times as many
iterations as the first comparison and the same 24-block schedule.
The table shows median changes within each block. The A/A columns
compare the two identical baseline runs. The candidate columns use
their mean as the reference.

| Control | A/A CPU | A/A elapsed | Candidate CPU | Candidate elapsed |
| --- | ---: | ---: | ---: | ---: |
| Two 8-ID segments | +0.36% | −0.32% | +0.12% | +0.12% |
| Set 16 constant IDs | −0.03% | −0.07% | −0.58% | −0.55% |
| Serialize 16 cached IDs | +0.28% | +0.25% | −0.55% | −0.55% |
| Set 256 IDs, runtime count | +0.60% | +1.12% | **+1.62%** | **+1.83%** |

Only the 256-ID setter remained a warning. It took 0.93% more CPU in
the first comparison and lost 16/24 CPU pairs in the extended run.
The latter measured median CPU times of 83.11 and 83.99 ns for the
two baseline runs and 84.99 ns for the candidate. The setter bypasses
the changed branch. It used 1,276 instructions and three allocation
requests totaling 2,176 bytes in both builds. Retain this control for
the next comparison. No cgroup throttling was recorded in any run.

## What changed

The first mutable borrow of an absent field initialized a 104-byte
temporary and copied it into the heap allocation. The trial inserts
a default box and initializes its empty vector directly. Compare
[base](base.svg) with [trial](new.svg). The first call to `force_vec`
dropped from 86 to 66 instructions, including allocation. Existing
fields still take the earlier branch, which clears cached bytes and
materializes pending wire data before editing. The field layout and
public API are unchanged.

[Base](base.json) and [candidate](new.json) include instruction totals
for 500 and 1,000 iterations inside `packed_window`. The difference
divided by 500 gives instructions per operation. Two 2,000-iteration
counting runs per cell agreed. All 17 ID cases matched on allocation
calls and requested bytes. Of the 16 other controls, append after
parsing saved one instruction and the other 15 matched.

## Build and replay

[The fixture](prepare.sh) uses the same generated consumer as
[PK-14p](../packed-setter-20261216/README.md). The [SHA-256 records](hashes.json)
match the driver, generated Rust files from both compilers and Cargo
lockfile across the earlier build and both arms here. The recorded
feature sets come from Cargo build fingerprints. Cargo's enabled
features differ from the earlier default build. This check uses
`json`, `text`, `reflect` and `std` at runtime and `codegen`, `reflect` and
`std` for the build dependency. Both variants omit the bundled
conformance messages to reduce build memory. The fixed32 benchmarks
that require those messages and the 140-case survey remain separate.

The driver compares wire output with Prost before each window, including
pushing signed values into an empty message, re-encoding after each push,
and verifying the original clone. Measurements used Rust 1.100.0, thin
LTO with one release codegen unit, build dependencies at opt-level 0
and Valgrind 3.24 on CPU 2 of a shared AMD EPYC 9V74 Linux x86-64 host.

From this directory, run `bash replay.sh` to check the saved results.
For a fresh run use the [same Linux dependencies](../packed-split-20261216/README.md#replay)
and an idle CPU. Substitute an available CPU for 2.

```sh
taskset -c 2 bash replay.sh "$(mktemp -d)/fresh"
```
