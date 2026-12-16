# Cached packed writes after a short edit

**Held · PK-14z.** The [previous cache](../sx-packed-write-traffic/README.md)
slowed even untouched fields. Forcing the getter inline recovered some
instructions. A [private trial](private.patch) still cost more on every
uint32 replay, so it stopped before timing. No production code changed.

The [next three trials](../sx-packed-replay/README.md) removed the
penalty on untouched fields or reduced the penalty after edits. None
cleared both checks.

## What the generated writer did

[Exclusive Callgrind counts](frames.csv) reconcile all 252 profiles
from PK-14y with its 53 operations, eight stages and 23 widths across
three builds. These are changes in simulated instructions per SX Large
write compared with [5b2f316](https://github.com/mingley/pure-protobuf/tree/5b2f3166c91e3dd7dfc3a84182ac2d49013ee584).

| Cached write | Writer | Separate uint32 getter | Other | Total |
| --- | ---: | ---: | ---: | ---: |
| Untouched, either input | −14,154 | +39,000 | 0 | +24,846 |
| Edited slice | +1,847 | +28,054 | −40.625 | +29,860.375 |
| Edited shared | +1,847 | +28,054 | +308.125 | +30,209.125 |

The baseline inlined lookup. The trial called `packed_bytes` separately
1,000 times. Untouched fields never read the short length marker, so
that marker cannot explain their 5.33–5.42% regression. In the eight
unrelated Numbers controls, two uint64 lookups added eight instructions
and two empty ZigZag64 lookups added four. Neither uses the marker.

## Isolate replay

The [public consumer](probe.rs) warms each field, then copies its cached
payload to a reusable destination 1,024 times. The [baseline](base.jsonl)
uses [3e860a7](https://github.com/mingley/pure-protobuf/tree/3e860a7296937750d72f52c1d247d3cf78fe3ed6),
whose packed source matches 5b2f316. The [held](held.jsonl) build
applies PK-14y. The [inline](inline.patch) control forces inlining on
that build. The private trial uses explicit lengths, keeps wire
normalization in the initializer and reuses a thread-local vector
without changing `PackedCodec`.

| Extra instructions per replay | Held | Inline | Private |
| --- | ---: | ---: | ---: |
| Untouched slice, 15–17 bytes | +15 | +5 | +7 |
| Untouched shared, 15–17 bytes | +14 | +4 | +7 |
| Edited, 15 bytes | +21 | +10 | +9 |
| Edited, 16 bytes | +15 | +4 | +2 |
| Edited, 17 bytes | +14 | +5 | +5 |
| uint64, 1/6/7/16 elements | +4 | 0 | +4 |

The 15-byte marker path still cost ten extra instructions after
inlining. Full and heap-backed payloads also lost ground. The
[allocation check](alloc.rs) wrote 1,024 independent edited fields.
At 15 or 16 bytes the [private trial](private-alloc.txt) made one
16-byte request and none after a second edit. It retains that scratch
per thread. At 17 bytes both builds made 1,024 requests per edit.
The check verified bytes, independent edits, owner release and
allocation-free rewrites. No full SX comparison, concurrency or
alloc-only qualification was run on the private trial.

## Replay

Use Linux x86-64, Rust 1.100.0, Python 3.11+, Valgrind 3.24 and cached
dependencies. Each JSON row gives case, width or element count, total
instructions and separate getter calls. Allocation rows give width,
then requests and requested bytes for each edit. Run from the repository
root on an available CPU.

```bash
d=docs/evidence/sx-packed-cached-write
python3 -B "$d/measure.py" "$d"
out=$(mktemp -d)
taskset -c 3 bash "$d/replay.sh" "$out"
```

To verify the original generated profiles, use the scratch directory
from the [PK-14y replay](../sx-packed-write-traffic/replay.sh).

```bash
python3 -B "$d/frames.py" "$previous_out" | diff -u "$d/frames.csv" -
```
