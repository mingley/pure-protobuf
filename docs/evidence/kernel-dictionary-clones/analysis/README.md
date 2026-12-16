# Why draw32 stops sharing buffers

[Decisions and controls](trace.md) · [Original inputs](../../kernel-byte-payloads/controls.py) · [Measured heap](../../kernel-payload-lifetime/first/clone/extras/fast.heap)

**The first miss happens during parsing.** In the `80f64fe` draw32
fixture the first 64 slots contain 30 values, each in its own bucket.
Slots and value IDs start at zero. The [parser](../../../../src/runtime/decode.rs)
accepts three blocks of eight starting at slot 64. At slot 95, ID 31
is absent. Its bucket holds ID 29. The full comparison fails, so the
parser rejects the entire block at slots 88–95 and stops
looking for aliases. ID 10 first appears even later, at 149.

The [clone](../../../../src/runtime/layout.rs) sees a sampled header at
slot 64. It reuses destination headers for 24 slots. Slot 88 contains
the same bytes as slot 53 (ID 23) but already has its own header. The
clone therefore stops at 88. The 1,000 independent buffers occupy 125
blocks. Six fixed requests plus nine per block give **1,131**. Draw16
covers all 16 values and reuses 960 slots, giving **78** requests.
Parse adds seven slot-vector growth requests in both cases.

## What to test next

A larger sample alone cannot resolve the two bucket collisions in this
32-value alphabet. With every ID in the sample, all 64 synthetic suffixes
still hit a displaced ID. Test whether reuse can resume after a miss while
keeping exact comparisons. Track copies across generations too. Changing
one draw16 wire value to ID 16 at slot 71 sends the clone down the
1,032-request long run path. Moving that change to slot 72 preserves
eight aliases but selects the more expensive block path for the rest.

## Scope and replay

[The model](trace.py) checks requests and cumulative requested bytes for
seven inputs against both saved builds. It models the eight-byte payloads
and x86-64 layout only. The archived counts constrain how many aliases
survived. They do not record pointer addresses. The model uses distinct
sample keys unless the last block deliberately overlaps the keys of slots
32–39. A replacement gives an existing value a new source header. These
edits, address placements and second clones are predictions.

Each synthetic seed uses SHAKE256 of `UK-07ad` followed by one byte
from 0 to 63, with each output byte reduced modulo the alphabet size.
Covered inputs replace the sample with complete cycles in ID order and
keep the same suffix. **Displaced** means present in the sample but
overwritten in the lookup table. **No aliases** counts misses in the
first eight slots of the suffix, a subset of failures.

From the repository root, run with Python 3.11 or later.

```bash
d=docs/evidence/kernel-dictionary-clones/analysis
python3 -B "$d/trace.py" | diff -u "$d/trace.md" -
```
