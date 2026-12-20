# Clustered edits and cross-thread disposal

These additional [drivers](drivers.patch) use the same generated Batch,
patched runtime and C library as the [promotion experiment](../README.md).
The executables and timing windows are separate. The [tables](tables.md)
include all 80 operations with each allocator.

[Raw samples](samples.csv.gz) · [Versions](versions.txt)

## Results

Two adjacent edits in the middle of 1,024 distinct eight-byte values
took 603 ns on glibc and 657 ns on jemalloc including parse and drop.
Both beat the two base runs and C in every block. A third edit triggered
expansion and cost 1,230 and 1,247 ns, with only 0/8 and 1/8 wins
against both base runs. Writing one position twice also triggered
expansion. With only eight values, even two distinct edits took more
than twice the C time.

For 512 edits, C won all eight comparisons for both contiguous and
alternating positions on each allocator. **Destruction alone** of a fully
edited array on another thread took 15.2 µs and 17.4 µs in this arm
against 1.03 µs and 0.69 µs in C. The glibc three-edit remote drop also
regressed against both Rust baselines in every pair. The next table
shows median thread CPU ns/message for `unique1024`.

| Allocator | Position and operation | Base | Repeat | Promotion | C | Wins vs Rust | Wins vs C |
|---|---|---:|---:|---:|---:|---:|---:|
| glibc | Same position twice, parse + edit | 1,145.9 | 1,134.7 | 1,191.5 | 5,300.2 | 1/8 | 8/8 |
| glibc | First half, parse + edit | 42,589.1 | 42,635.9 | 44,437.2 | 8,752.5 | 0/8 | 0/8 |
| glibc | Every other position, parse + edit | 42,631.5 | 42,516.4 | 44,402.0 | 8,686.1 | 0/8 | 0/8 |
| glibc | Three adjacent, remote drop | 144.7 | 141.4 | 243.1 | 852.6 | 0/8 | 8/8 |
| glibc | All positions, local drop | 15,376.7 | 15,274.4 | 15,438.6 | 1,121.8 | 3/8 | 0/8 |
| glibc | All positions, remote drop | 15,315.5 | 15,255.5 | 15,199.5 | 1,032.7 | 5/8 | 0/8 |
| jemalloc | Same position twice, parse + edit | 1,166.2 | 1,197.1 | 1,221.8 | 5,409.9 | 0/8 | 8/8 |
| jemalloc | First half, parse + edit | 31,713.0 | 31,382.4 | 32,828.2 | 8,802.5 | 0/8 | 0/8 |
| jemalloc | Every other position, parse + edit | 32,099.6 | 31,824.7 | 32,920.7 | 8,848.5 | 0/8 | 0/8 |
| jemalloc | Three adjacent, remote drop | 373.1 | 378.0 | 369.4 | 628.9 | 4/8 | 8/8 |
| jemalloc | All positions, local drop | 16,704.4 | 16,676.8 | 16,812.4 | 102.0 | 1/8 | 0/8 |
| jemalloc | All positions, remote drop | 17,489.7 | 17,005.9 | 17,392.7 | 692.6 | 2/8 | 0/8 |

## Work measured

- `edit` parses, applies all assignments and destroys one message.
  `clone` starts from a prepared edited donor and destroys the new copy.
  Both time 256 batches after 16 warmups. Eight balanced orders compare
  base, its identical repeat, promotion and direct C upb FASTTABLE.
- `repeat2` writes the same value twice at the middle slot. `front2`,
  `middle2`, `middle3` and `tail3` are adjacent slots. `spread3` uses
  first, middle and last. `adjacent_half` replaces the first half.
  `spread_half` replaces every second value starting with the first.
  The 1,024 variable-length values include a 128-byte outlier and a
  tail of lengths 14, 15 and 16. Those last two exceed inline capacity.
- [Rust](disposal.rs) and [C](disposal.c) prepare eight independently
  edited messages on the creating thread. A persistent second thread
  exists in both modes. `local` destroys all eight on the creator.
  `remote` transfers exclusive ownership to the worker, then waits for
  all eight destructions before preparing another batch. Rust clears
  the batch vector, reusing its storage. C frees the eight independent
  arenas. Each C replacement copies every nonempty value into its
  destination arena. Rust can retain one empty arena per thread.
- Destruction uses 128 batches after 16 warmups. The clocks cover only
  the releasing thread's work inside each batch, including timer
  overhead. They exclude setup, synchronization, transfer and eventual
  worker teardown. Both threads inherit CPU 3, so these measurements
  cannot establish cross-core latency. Samples use thread CPU time and
  include monotonic batch wall percentiles.
- Before timing, each build checks exact serialization. An independent
  transfer check compares nonempty payload addresses against the donor,
  releases the donor and overwrites the input wire. The receiving
  thread verifies canonical bytes and drops the detached message.
  C retains its descriptor arena through the join. All 30 cases passed on both
  allocators for both Rust builds and C.

## Reproduce

After the [primary build](../README.md#reproduce), reuse the same
`out`, `p` and `cpu` variables. Supply the same optional third argument
if reusing a prebuilt `libfast.a`. Run both controls in isolation.

```bash
q=$p/probes
bash "$q/build.sh" "$out" "$PWD/third_party/protobuf"
taskset -c "$cpu" python3 -B "$q/probe.py" "$out" --check
taskset -c "$cpu" python3 -B "$q/probe.py" "$out" --timing
python3 -B "$q/tables.py" "$out/probes"
```

Verify the archived table directly from the repository root.

```bash
q=docs/evidence/kernel-short-owners/sparse/promotion/probes
python3 -B "$q/tables.py" "$q" | sed '$d' | diff -u "$q/tables.md" -
```
