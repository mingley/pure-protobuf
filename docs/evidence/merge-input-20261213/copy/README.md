# Should I copy a payload before merging it?

If you can borrow the original input, pass that slice to
[`merge_from_bytes`](../../../guides/performance.md#when-the-original-bytes-matter).
Copying into a reusable vector and then reading the copy took **2.16–2.37×
as much pbrs CPU** as reading the original slice in this small ID workload.
Both paths validate incoming bytes. Neither allocated inside the loop.

## Where does the extra time go?

[The earlier comparison](../README.md) found a loss when a generated
consumer immediately read its own encoded output. PK-19f replaces the
encoder with a byte copy while holding the rest of the work fixed.

**Reading the new buffer still costs more, even after removing the
encoder.** For each pair below the caller produces and exposes the same
output. Only the input to the merge changes. The reference slice has the
same content as the new output and lives separately from the copy source.
The last column divides CPU for reading the new output by CPU for reading
the reference. A value above one means reading the new output took longer.

| Writer | Consumer | Read output, CPU ns | Read reference, CPU ns | Output / reference |
| --- | --- | ---: | ---: | ---: |
| Copy bytes | pbrs | [18.38–20.15](copy.svg) | [12.38–12.73](copyref.svg) | 1.48–1.61× |
| Copy bytes | Prost | 17.20–17.52 | 12.04–13.30 | 1.30–1.44× |
| Encode a message | pbrs | [16.92–17.26](encode.svg) | [14.85–15.17](encoderef.svg) | 1.13–1.15× |
| Encode a message | Prost | 15.29–15.89 | 15.91–16.57 | 0.94–0.98× |

This rules out the generated writer as the only explanation for the
pbrs loss. It does not isolate a processor mechanism. The read address
changes, and the compiler can generate different code for each path.
For example, pbrs used 197.6 simulated instructions to copy and read
the output, one **fewer** than when reading the reference.

## How does pbrs compare with Prost?

These are local **dev-loop** measurements for generated Rust bindings on
`0c2fb0d8c891d4b93c25345d1049c52808105114` with Prost 0.14.4.
Here the ratio is Prost CPU divided by pbrs CPU. Higher favors pbrs.
None of these matched operations reached the 3× goal.

| Operation | Prost / pbrs | pbrs p50 / p99 ns | Prost p50 / p99 ns |
| --- | ---: | ---: | ---: |
| [Read existing bytes](read.svg) | 1.18–1.21× | 30 / 40–50 | 30 / 40–41 |
| Copy and read the output | 0.86–0.94× | 30 / 51 | 30 / 51 |
| Copy and read the reference | 0.96–1.06× | 30 / 50–51 | 30 / 50–51 |
| Encode and read the output | 0.90–0.93× | 40 / 50–60 | 40 / 50–60 |
| Encode and read the reference | 1.04–1.11× | 40 / 50–60 | 40 / 50–60 |

The empty timer measured 20 / 31 ns. These percentiles have little
resolution for such small operations. The [report](../report.py) also
shows elapsed time, instruction counts and allocation requests.

The `quiet` cases observe only the merged state inside the loop. They
keep the final byte check. The compiler may remove intermediate writes,
particularly when the caller reads the reference. For example, copying
and reading the copy favored pbrs by 1.05–1.12× under this contract.
Keep these controls separate from cases that require the encoded output.
The `typed` case starts with a valid message and stays within pbrs.

## Reproduce

From the repository root, replay the [short](short.json.gz) and
[long](long.json.gz) captures with Python 3 and the shared helpers.

```sh
bash docs/evidence/merge-input-20261213/copy/replay.sh
```

For a fresh Linux run, follow the [tool requirements](../README.md#reproduce)
and replace `2` with an allowed CPU other than the highest available one.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/merge-input-20261213/copy/replay.sh "$work/capture"
```

The [consumer](probe.rs) cycles over the same [shuffled inputs](../probe.rs)
for both peers. Each ID has a one-byte tag and a one- to ten-byte value.
The [capture](../capture.py) verifies 100 prefixes per case before timing.
The 114 cases cover two links, three orders, nine paths per peer and one
pbrs typed control. Each range spans twelve medians from 16 paired blocks
on two CPUs and both links, or twelve nearest-rank percentiles from
16,384 samples each. CPU 4 ran 500,000 iterations per block and CPU 2
ran 2,000,000. The shared AMD EPYC 9V74 host reported no throttling.

**Follow-up.** The existing-byte profile spent 34% of simulated
instructions in `decode_varint_slow`. [Combining continuation bits](../../varint-merge-20261213/continuations/README.md)
helped individual reads but slowed a message with 80 integer occurrences.
Both trial patches are available for comparison.
