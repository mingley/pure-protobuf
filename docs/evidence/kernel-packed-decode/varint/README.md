# Parsing packed integer lists through Google-generated bindings

**December 16, 2026 · local dev-loop comparison.** **Hold this change.**
The list of 120 integers improved by 1.03–1.05× over the current kernel
but still took more CPU than C upb. Another list starting with −1
slowed down in both comparisons. These results stay outside the current
benchmark table.

The [candidate](candidate.patch) reads each packed varint before
converting it to the field's integer or boolean type. The enum path
still checks the descriptor and preserves unknown numbers. This is an
independent change from the [presence experiment](../presence/README.md).

[Baseline `5114f45`](https://github.com/mingley/pure-protobuf/commit/5114f45e34e3da019bd1f9854f70205154fe3b8c) · [Previous decoder](../by-value/README.md) · [Public caller](../read.rs)

## Fresh parse and drop

The first row parses 40 repetitions of `1, 2, 128`, a mix of single- and
two-byte int64 values. The [canonical fixtures](../../kernel-packed/cases.py)
also exercise long values before short ones, repeated fixed-width fields
and mixed messages. Both Rust and [C upb](../read.c) check required
fields, expose each result to an optimization barrier and release it.

| Input | Instructions before → after | Prior Rust ns | Candidate ns | C upb ns | Prior / candidate | C / candidate |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 120 integers | 9,131 → 8,894 | 514.51 | 498.30 | 433.56 | 1.028× / 1.047× | 0.877× / 0.878× |
| −1 then ten ones | 3,291 → 3,281 | 193.31 | 193.51 | 91.55 | 0.984× / 0.977× | 0.475× / 0.470× |
| Two large integers | 2,400 → 2,397 | 137.62 | 133.98 | 63.17 | 1.023× / 1.013× | 0.466× / 0.465× |
| One then two large integers | 2,424 → 2,420 | 138.97 | 138.25 | 64.48 | 1.008× / 1.027× | 0.468× / 0.480× |
| One boolean | 2,147 → 2,149 | 125.99 | 123.91 | 50.81 | 1.006× / 1.016× | 0.412× / 0.414× |
| 256 fixed64 | 3,677 → 3,678 | 226.12 | 224.53 | 99.10 | 1.006× / 1.018× | 0.446× / 0.445× |
| 256 booleans | 3,775 → 3,772 | 229.11 | 228.31 | 535.28 | 1.007× / 1.004× | 2.345× / 2.356× |
| Mixed | 20,727 → 20,723 | 1,430.95 | 1,457.54 | 974.84 | 0.990× / 1.004× | 0.672× / 0.671× |

Times are median process CPU ns per call from the [21-case comparison](quiet/timing.jsonl).
Ratios use paired CPU times. Each ratio column shows that run, then the
[eight-case repeat](quiet/focus/timing.jsonl) or [two additional
integer cases](extra/timing.jsonl). Above 1 favors the candidate.
All 24 process orders include two runs of the same baseline executable
to expose variation. The compiler was Rust 1.100.0. The peer is C upb
35.1 on the same Linux x86-64 AMD EPYC 9V74 host, CPU 0. None of the three runs saw added cgroup throttling.

## Why hold it

The list starting with −1 used more CPU than the first baseline in
32 of 48 pairs. Even against the second baseline, the ratios were
0.991× and 0.980×. The two baselines themselves differed by 0.5%
and 0.2%. Median batch wall time divided by count increased from
182.98 to 187.45 ns in the full run and from 183.24 to 187.46 ns on
repeat. The candidate lost this wall comparison in 42 of 48 pairs.

The mixed loss did not repeat. A 1 KiB bytes field had a 0.983× CPU
ratio in the full run and was outside the repeat. The 2× target
against C upb remains open for the packed integer workloads.

## Instructions and allocation checks

[Before](base.jsonl) · [After](fast.jsonl) · [Before profile](base.svg) · [After profile](fast.svg)

Callgrind counted eight parses. The first row used 237 fewer
instructions per call (−2.60%). Across the other 20 inputs the largest
increase was 0.09%. All 72 canonical inputs round-tripped in both Rust
arms and C. Allocation counts, requested bytes and frees matched between
the two kernels on these and all [189 split inputs](split.txt).
The first row still made 12 allocation requests and requested 4,514
bytes per operation.

An additional [schema](numbers.proto) and [consumer of generated code](numbers.rs)
check typed reads at the signed, unsigned and ZigZag limits. They also
cover non-minimal booleans and retention of complete values before
truncated and overflowing tails across all seven integer and boolean
types. Both the canonical wire checks and 50 kernel tests passed with
Rust 1.85 and 1.100. This experiment leaves native generated Rust bindings
and RPC code unchanged.

## Reproduce

Run from the repository root with the [same setup](../README.md#reproduce),
including protoc 35.1, GCC 14.2 and Valgrind 3.24. The replay uses
a temporary copy of the pinned source. Remove `--check` for timings.

```sh
d=docs/evidence/kernel-packed-decode/varint
python3 -B "$d/check.py"
python3 -B "$d/../timing.py" "$d/quiet"
python3 -B "$d/../timing.py" --focus "$d/quiet/focus"
python3 -B "$d/repeat.py"
bash "$d/replay.sh" --check
```
