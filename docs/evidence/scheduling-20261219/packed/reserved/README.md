# Decoding short runs into reserved space

**Disabled.** The [trial](trial.patch) decodes mixed-width `int32` and
`uint32` runs of 16–32 bytes when the decoded vector has enough room.
A continuation mask locates each start. Each value contributes only its
own low 32 bits, including negative or overlong encodings. Uniform runs,
growth and malformed prefixes use the existing decoder.

[All 72 comparisons](cases.md) · [Fixed](packed.csv) · [Shuffled](shuffled.csv) · [Allocations](counts.csv) · [Builds](binaries.sha256)

Release builds on one pinned core, eight paired blocks per case. The
tables label the trial `pbrs` and the unmodified a95bcbab build `before`.
Speed ratios use the median of paired ratios. Values above one favor
the trial. The separate allocation check used 1,024 iterations per case.
Wire hashes and checksums agree across all three implementations. Calls
and requested bytes match the original in all 72 cases.

| Full read | Before/trial | Wins | Prost 0.14.4/trial |
| --- | ---: | ---: | ---: |
| Fixed int32 × 8 | 1.03× | 6/8 | 0.79× |
| Fixed uint32 × 8 | 1.01× | 4/8 | 0.68× |
| Shuffled int32 × 8 | 1.22× | 7/8 | 0.87× |
| Shuffled uint32 × 8 | 1.32× | 8/8 | 0.80× |
| Fixed int32 × 256 | 0.95× | 0/8 | 1.00× |

On unrounded paired medians, 11/24 full reads slowed against the
original and 14/24 lost to Prost. Twelve parses and seven round trips
slowed. Some losses are in unchanged paths. The [repeat traversal
binary](visits.md) used [six separate blocks](visits.csv). Its one-visit
shuffled results reversed the comparison to Prost. Keep those builds
separate. The fixed eight-value reads still trailed Prost.

The [publication check](../publication/) separates first access from
parsing and tests one possible explanation for the remaining deficit.

## Replay from the repository root

```sh
d=docs/evidence/scheduling-20261219/packed/reserved
CORE=3 bash "$d/replay.sh"
python3 -B "$d/../view/visits.py" "$d"
```

The [script](replay.sh) creates a temporary worktree. It reports the
directory containing fresh samples, allocation checks and visit results.
The visits driver calls the trial `view`. On a checkout of a95bcbab with
the patch applied, the following checks passed, including 85 storage
tests, 565,793 differential inputs and 12,580 boundary inputs.

```sh
cargo test --locked -p pbrs --test repeated_storage
PBRS_VARINT_BULK_N=500000 cargo test --locked -p pbrs --lib -- \
  reserved_mixed_values_stop_at_their_own_terminators bulk_varint_differential_campaign --test-threads=1
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi --lib
```
