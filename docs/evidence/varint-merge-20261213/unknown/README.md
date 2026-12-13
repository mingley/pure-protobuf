# Does moving unknown fields out of line speed up merges?

**Keep the current generator.** On both link layouts, the [trial](outline.patch)
added one simulated instruction per known field. It left the extra cost
per merge call unchanged. The [stock comparator](compare.txt) rejected
11 of 14 cases on each layout. The patch applies only in scratch.

PK-19i is a **dev-loop** study of generated Rust bindings at
`d41a388529593e995d17430dbd58fb899bfd27ad`. It also adds a
[recovery test](../../../../tests/runtime.rs) at `5ba7ae0`. Neither
the runtime nor the code generator changed.

## What was the hypothesis?

Moving unknown-field capture and insertion into one private helper
might reduce the work of entering a known-field merge. An unknown
number or an unexpected wire type must still reach the same decoder
with the same cursor and group depth. The trial kept these operations
together behind `#[inline(never)]` and left the wire decoder alone.

We targeted 2% fewer instructions for one and two fields per call
in the [split comparison](../splits/README.md). A primary regression
above 1% in any control rules out adoption. Both targets got worse.
The generated consumer's executable `.text` shrank by 80 bytes in
the normal layout and 191 bytes in the shuffled one.

## What changed?

For each split row the caller reuses a destination and merges the
same 520 bytes, with 80 occurrences of one field. The remaining
[controls](controls.rs) create a fresh message, merge and drop it.
Each CPU range covers four medians of 16 paired changes. Positive
means slower. Allocation calls and requested bytes stayed identical.

| Work per sample | Instructions before → trial | CPU change | Allocation calls |
| --- | ---: | ---: | ---: |
| 80 calls | [10,321](normal/base-1.svg) → [10,401](normal/trial-1.svg) | −7.25% to +2.88% | 0 |
| 40 calls | 8,641 → 8,721 | −6.32% to +5.40% | 0 |
| One call | [7,003](normal/base-80.svg) → [7,083](normal/trial-80.svg) | −4.12% to +9.35% | 0 |
| Empty | 31 → 31 | −0.63% to +0.73% | 0 |
| One known varint | 95 → 96 | −9.43% to −7.72% | 0 |
| One unknown varint | 505 → 519 | −3.08% to −0.07% | 2 |
| Wrong wire type | 683 → 699 | −2.32% to +1.17% | 3 |
| Unknown group | 963 → 976 | +6.29% to +8.22% | 4 |
| Mixed known and unknown | 751 → 796 | −1.51% to +1.74% | 2 |
| Truncated length-delimited field | 621 → 653 | −7.89% to −5.95% | 2 |
| Mismatched group end | 606 → 622 | −0.92% to +2.34% | 2 |

The known varint improved by CPU in 62 of 64 pairs. Unknown groups
lost 62 of 64. Across all six split sizes, 194 of 384 pairs lost.
For one whole message the slow varint decoder accounted for 57.5%
of baseline instructions and 56.8% in the trial. Its smaller share
comes from the increase elsewhere. The baseline and trial both
spent 42 extra instructions per additional call, including the loop.

**Prost comparison.** For known fields on the pinned generator, the
faster Prost 0.14.4 CPU reading in each paired block divided by pbrs
CPU ranged from 1.04× to 1.40× across split sizes and runs.
No median reached 3×. For the single-call baseline pbrs p50 ranged
from 351 to 360 ns and p99 from 361 to 621 ns. Relinking also changed
the unchanged Prost control. Compare these results within this driver.
Prost does not preserve unknowns, so the retention controls compare
only pbrs revisions.

## What survives an interrupted merge?

A `Timestamp` can carry a length-delimited field numbered 1 even
though `seconds` uses a varint. The former is preserved as unknown.
The test places it between previously captured and incoming unknowns,
then appends a truncated length-delimited field, a truncated fixed32 or
a mismatched group ending. Both borrowed and shared byte inputs must
report an error. The completed fields survive in order, the cached
size reflects those fields and a subsequent merge appends cleanly.

[Google Python and upb](peers.py) agreed on these cases. Their behavior
can differ for [an incomplete **known** varint](../splits/README.md#what-survives-an-error).
For an update that must succeed as a whole, see the
[clone example](../../../guides/performance.md#keep-the-original-on-a-failed-merge).

## Reproduce

From the repository root, replay the saved data with Python 3.
The peer checks require Python `protobuf==7.35.1`.

```sh
here="$PWD/docs/evidence/varint-merge-20261213/unknown"
python3 -B "$here/replay.py"
cargo test --locked -p pbrs --test runtime failed_merge_keeps_complete_unknowns
PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=python python3 -B "$here/peers.py"
PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=upb python3 -B "$here/peers.py"
```

Export the [baseline](normal/base.json) and [trial](normal/trial.json)
counters with wall samples. The stock comparator should exit **1**
for this rejected trial on each layout. The trial ID includes the
Git blob hash of the patched generator source.

```sh
out=$(mktemp -d)
python3 -B "$here/replay.py" --export "$out/reports"
for link in normal shuffled; do
    cargo run --locked --manifest-path bench/devloop/Cargo.toml --bin devloop -- \
        compare --baseline "$out/reports/$link/base.json" --current "$out/reports/$link/trial.json"
done
```

For a fresh Linux run use a full checkout, GNU patch, GNU size and
the [split study tools](../splits/README.md#reproduce). Choose an
allowed CPU other than the highest one for the longer repeat.

```sh
here="$PWD/docs/evidence/varint-merge-20261213/unknown"
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
cd "$work"
for rev in base trial; do
    bash "$here/build.sh" "$rev"
    for link in normal shuffled; do
        (cd "$link" && python3 -B "$here/probe.py" --snapshot "$rev")
    done
    (cd normal && bash "$here/profile.sh" "$rev")
done
REPEAT_CPU=2 bash "$here/capture.sh"
python3 -B "$here/replay.py" --data "$work"
```

The capture uses 16 paired blocks on each of CPUs 4 and 2 on a shared
AMD EPYC 9V74, Rust 1.100.0, protoc 35.1 and Valgrind 3.24.
Callgrind counts subtract 500 updates from 1,000 and divide by 500.
Each allocation count averages 2,000 operations. The [driver](probe.py)
sets the iterations per case and quadruples them on the second CPU.
The two [link layouts](build.sh) use separate timing and allocation
binaries. CPU windows recorded no throttling. The report includes
elapsed time and p50/p99 from 16,384 samples per case per run,
sorted within each block to preserve ranks. The optional export describes the
archived host only.

**Next test.** Compare direct matching of common one-byte scalar
keys against decoding the field number and wire type separately.
Keep the fallback for multi-byte, [non-minimal](../../bounded-tags-20261212/README.md),
unknown and wrong-wire keys. Check small and larger schemas, generated
size and the same interrupted updates before considering a rollout.
