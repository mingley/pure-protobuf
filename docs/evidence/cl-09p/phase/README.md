# Does changing the start move the late offers?

**The peak moved to a different offer position and stayed at the same
clock phase** when we shifted the start by one 250 µs tick. All twelve
windows still exceeded the historical lag budget at both submission
and admission. Keep the 80 µs guard unchanged pending an isolated run.

CL-09p · [a332b64](https://github.com/mingley/pure-protobuf/commit/a332b64237f135a716f9e9af3102ce1a24ef0b25) · [All attempts](raw.jsonl.gz) · [Earlier observation](../README.md#did-the-timer-return-too-late)

## Which offers missed?

We grouped late submissions whose previous submission and timer read
were at or before the current due time. We used the **due time modulo 1 ms** on
`CLOCK_MONOTONIC`. A 250 µs start shift rotates the four positions.
A 125 µs shift samples four different phases. Each phase had 7,500
measured attempts per start across both datagram runs and the queue.

| First due (µs) | First timer expiry (µs) | Busiest due phase (µs) | Position of four | Misses there / all in group |
| ---: | ---: | ---: | ---: | ---: |
| 375 | 295 | 625 | 2 | 479 / 605 |
| 125 | 45 | 625 | 3 | 497 / 611 |
| 0 | 920 | 0 | 1 | 501 / 662 |
| 250 | 170 | 0 | 4 | 752 / 915 |

The same phase led both halves of every window at each start. The
[replay](phase.py) checks the recorded absolute first due, timer read
and submit against the original rows, including warmup. The [patch](phase.patch)
aligns the first due and prints these timestamps after measurement.

All 120,000 offers and 768 warmups arrived. Of 3,719 submissions over
16.6236 µs, 601 were already late at the previous submission, 324 more
at timer read, and one had part of the budget left. The other 2,793 are
in the table. Admission missed on 72,305 offers, including 1,347 at
least one tick late. Process CPU ranged from 84.58 to 90.68 µs per
attempt including warmups. Replay also shows both thread costs.

The [generator](../README.md) used one fresh process per window. We
shuffled the four blocks and the two identical datagram controls and
one 64-slot queue within each. CPUs 0 and 4 were pinned on a shared
AMD EPYC 9V74 VM. Other builds ran. The four-CPU quota recorded zero
throttles. Each start ran in just one block. The two sets of phases
also ran in separate halves of the experiment. The data cannot identify
the source of the pauses. Repeat with isolated cores and interleaved
offsets before timing RPCs. No endpoint comparison ran here.

## Reproduce

Replay offline with Python 3.11 or newer from the repository root.

```bash
d=docs/evidence/cl-09p/phase
python3 -B "$d/phase.py"
python3 -B "$d/test_phase.py"
```

For a fresh diagnostic on Linux x86-64 with cgroup v2, select two
distinct available cores. The [queue patch](../queue.patch) applies first.

```bash
set -euo pipefail
d=docs/evidence/cl-09p/phase
tmp=$(mktemp -d)
src=docs/evidence/cl-09o/admit.rs
patch --batch --fuzz=0 -o "$tmp/channel.rs" "$src" < "$d/../queue.patch"
patch --batch --fuzz=0 -o "$tmp/base.rs" "$src" < "$d/phase.patch"
patch --batch --fuzz=0 -o "$tmp/queue.rs" "$tmp/channel.rs" < "$d/phase.patch"
for arm in base queue; do
    rustc +1.100.0 --edition=2024 -O -D warnings "$tmp/$arm.rs" -o "$tmp/$arm"
done
python3 -B "$d/phase.py" "$tmp/raw.jsonl.gz" --capture "$tmp" --sender 0 --receiver 4
```
