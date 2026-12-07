# Profiling the 12-byte reflected Person

On commit `6a02108ebf9ce3220cdd173ca0d4320b33dde681`, the original
public parse-and-read benchmark took **307.28 ns for pbrs and 296.17 ns
for prost-reflect**. Native won one of six paired elapsed-time blocks.
Parsing, editing and encoding still favored pbrs, 386.51 ns versus 731.33 ns.
The gap reproduced with correct optional presence, unknown retention, and
two-way wire interoperability. [Original operation definitions](../README.md) · [Raw observations](timings.csv)

The isolated getter favors pbrs. Reading a parsed name took 3.68 ns of
process CPU versus 5.28 ns for the peer. Constructing and dropping an
equivalent owned message took 17.06 versus 5.55 ns. Parsing empty wire
took 51.49 versus 18.21 ns. Neither implementation requested heap storage
for these three operations. Adding one unknown varint to empty wire
raised CPU by about 64 ns on both paths. The full Person requested three
allocations from each implementation, totaling 824 versus 728 bytes.
Pool handles, warm table lookup and other fixed parser setup enter the
empty-wire measurement; it does not isolate an individual instruction.
[Allocation batches](allocations.csv) · [Public API operations](operations.rs)

## Rejected ownership change

The experiment borrowed the root pool and compiled table for the parse
frame, removing their extra ownership operations. Returned messages kept
their owned handles. The existing pool cache, field storage and dispatch
were used in both versions. The table gives the median paired change in
process CPU versus `6a02108`, with each capture's order reversed in the
other capture. Negative values use less CPU.

| Public operation | Capture A | Capture B |
| --- | ---: | ---: |
| Construct and drop a pooled Person | +0.19% | −0.34% |
| Read the already parsed name | +3.16% | +5.77% |
| Parse empty wire | +4.13% | +2.09% |
| Parse one unknown | +0.60% | −0.76% |
| Parse known fields and read name | −0.58% | −1.39% |
| Parse the full Person and read name | −0.59% | −0.23% |
| Parse, edit and encode Person | −1.39% | −1.55% |
| Parse eight unknowns | −2.71% | −1.87% |
| Parse nested address and unknowns | −3.86% | −1.23% |
| Parse repeated tags and a map at field 16 | −5.15% | −2.83% |

The prototype won only 4/8 and 5/8 full-Person blocks and still took
1.043× and 1.059× the peer's time. The empty parse regressed in both
captures. All heap requests, cumulative requested bytes and frees matched
the baseline for every operation at batches of 256 and 512. The existing
parser remains the baseline for further profiling. Isolating warm
table lookup from field dispatch and storage would narrow the remaining
cost. [Archived experiment applied only during replay](borrowed-context.patch)

Both implementations used the same 437-byte protoc 35.1 descriptor and
locked dependencies. Each measurement checked typed nested values, root
and child pool identity on pbrs, unknown counts, optional email presence,
repeated and sparse-map fields, exact serialized bytes and peer reparse.
The first six-block profile and two eight-block comparisons used fresh
processes on CPU 4 of an AMD EPYC 9V74, rotated case order and alternated
implementation order. Some compilation ran on other cores. All four
captures recorded zero new cgroup throttling events. CPU and elapsed
time are separate columns. The getter and constructor controls also
reflect ordinary process and binary layout variation.
[Allocator hook](alloc_counts.rs) · [Source and analysis](replay.py)

## Replay

The first command validates all 648 timing and 80 allocation rows. Using
Rust 1.100.0, protoc 35.1 and Linux, the second rebuilds both consumers
in a new scratch directory and repeats their semantic and allocation
checks. Change `--mode verify` to `--mode time --cpu 4` to rerun the
counterbalanced timings on an available CPU.

```sh
probe=docs/evidence/reflection-person-20261207/parse-cost/replay.py
python3 "$probe"
python3 "$probe" --repo "$PWD" --work "$(mktemp -d)" --mode verify
```
