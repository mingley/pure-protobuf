# Choosing a connection

The [trial](picker.patch) starts at the same rotating index, scans the two
contiguous ranges on either side of it and stops at the first idle slot.
A slot limit is at least one, so no later slot can improve that choice.
Rust 1.100 still divides once to compute the initial index. The old loop
also divided for every subsequent position. Ties rotate as before.
Saturated pools still pick the smallest load.

**Disabled.** With four connections the [fixed-server comparison](../connections.md#first-idle-connection-in-a-pool-of-four)
lost throughput in nine of 18 cases, including 128 uploads with both peers.

## Isolated cost

Median baseline ns per selection and paired speedups on the original
7d65afde and the patch. Read across each row for the same load.
Each of these cases favored the trial in 16 of 16 blocks.

| Connections | Busy ns | Busy | Idle ns | Idle | Saturated ns | Saturated |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2 | 8.79 | 1.141× | 8.78 | 1.984× | 8.78 | 1.147× |
| 4 | 15.10 | 1.267× | 14.69 | 3.415× | 14.74 | 1.300× |
| 8 | 24.66 | 1.329× | 24.53 | 5.681× | 24.90 | 1.332× |

The [85-case table](final-summary.csv) includes empty, single-slot and
large pools. The single-slot ratios were 0.998–1.007×. Empty pools use a
static error string, so they exclude the production error allocation.
The [additional cases](small-summary.csv) force a choice between a
saturated slot with count one and an eligible slot with count two, and
between two tied eligible slots separated by a saturated one. The ratios
range from 1.158 to 1.233×.

## Controls

The [fixture](fixture.rs) reads actual relaxed atomics through shared
references. It varies the slot count, the number of load records,
counts, advertised limits, initial rotation and counter overflow. The
[checks](final.verify) cover 14,908,124 exhaustive combinations and
173,040 wider or irregular ones. Each checks the result and next
counter. All 1,066 library tests and strict Clippy passed on the trial.

The [pilot](pilot.csv) compares eight alternatives including the original.
The [two-way comparison](final.csv) and [constrained cases](small.csv)
balance order in each block pair, reset the rotation after warmup and check
equal iteration counts and checksums. These are wall-clock timings on
one thread with fixed loads. The test excludes concurrent cache traffic,
request creation and all socket work.

## Replay

Run from the repository root on Linux with Rust 1.100 and Python 3.
Choose an available CPU. Use a common lock file if sharing the host.

```bash
data=docs/evidence/scheduling-20261219/picker
CORE=3 bash "$data/replay.sh"
```

The [replay](replay.sh) checks out 7d65afde, applies the patch and extracts
the two functions. It verifies the source hashes and the differential
counts before collecting measurements in a new directory.
