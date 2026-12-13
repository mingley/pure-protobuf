# Does the source of the merge change its cost?

**Yes, for this generated ID workload.** If you need both the encoded
update and the merged state, [borrow the typed update](../../guides/performance.md).
That took 39–41% less CPU than encoding and immediately merging those
bytes in pbrs. Incoming bytes still need validation.

These are local **dev-loop** measurements for PK-19d on commit
`4fa36dcd35d791d058655b88d9387583da54a662`, using Prost 0.14.4 and
the same [generated schema](../../../proto/codec_cases.proto).
The measurements cover native bindings only. They say nothing about
Google's kernels or gRPC performance.

## Where the lead changes

The caller starts with a generated message in all rows except `read`.
Both peers use preallocated output and reuse the destination. The last
column divides Prost CPU time by pbrs CPU time. Higher favors pbrs.
Each range spans twelve medians across three input orders, two links
and two CPUs. No matched case reached 3×.

| Case | What the caller does | pbrs CPU ns | Prost CPU ns | Prost / pbrs |
| --- | --- | ---: | ---: | ---: |
| `encode` | Keep the encoded output | 9.17–9.49 | 11.47–12.22 | 1.16–1.30× |
| `read` | Merge existing bytes | 8.49–8.71 | 10.13–10.40 | 1.18–1.22× |
| `fresh` | Keep the output and merge from it | 17.41–17.75 | 15.38–15.94 | 0.87–0.91× |
| `split` | Keep the output and merge from an identical prebuilt slice | 15.13–15.55 | 15.71–16.68 | 1.02–1.09× |
| `relay` | Encode and merge, consuming only the merged state inside the loop | 17.80–18.48 | 11.65–12.37 | 0.65–0.67× |

The `split` control **still encodes** the same update. Only the slice
passed to the byte merger changes. Using a separate input reduced pbrs
CPU time by about 13–14%. The separate vector also changes memory
access, so this experiment cannot identify one hardware cause.

In `relay`, the encoded slice no longer passes through `black_box` on
every iteration. The consumer still verifies the final bytes. That
change helped Prost and slightly slowed pbrs. Keep the output contract
fixed when comparing either approach. The [previous study](../reused-id-20261213/README.md)
used separate arrays for each peer and one input order. Here both
peers index one array with the same stride. Comparing times across
these drivers would mix a harness change into the result.

## When the original message is still available

`typed` uses `current.merge_from(update.as_view())` after exposing the
same encoded output as `fresh`. The source already contains a valid
generated ID with no unknown fields. This call avoids decoding, so the
comparison below stays within pbrs. Timings include indexing the input.

| Path | CPU ns | Simulated instructions | p50 / p99 ns |
| --- | ---: | ---: | ---: |
| [Merge freshly written bytes](fresh.svg) | 17.41–17.75 | 254.3 | 40 / 51–60 |
| [Merge prebuilt bytes](split.svg) | 15.13–15.55 | 255.3 | 40 / 51–60 |
| [Merge the typed update](typed.svg) | 10.41–10.70 | 137.5 | 30 / 50 |

All measured loops made zero allocation requests. Setup allocated the
messages and buffers before timing. The empty timer measured 20 / 31 ns
at p50 / p99, limiting small latency comparisons. The report includes
both peers' elapsed time, latency, instructions and allocation counts.

## Reproduce

From the repository root, replay the saved data with Python 3.

```sh
bash docs/evidence/merge-input-20261213/replay.sh
```

For a fresh capture use Linux, Git, Rust 1.100.0 with LLD, protoc 35.1,
Python 3.12 and Valgrind 3.24. Choose an allowed CPU other than the
highest one for `REPEAT_CPU`.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/merge-input-20261213/replay.sh "$work/capture"
```

The [consumer](probe.rs) shuffles 100 nonzero IDs, ten per varint width,
with seeds 279, 1193 and 8887. Before timing, [capture.py](capture.py)
stops the consumer at every position in each cycle to check every
result. The [build](build.sh) uses thin LTO, one codegen unit and a
second link with shuffled text sections. Each executable runs 2,048
warmup calls before each measured window.

On this shared AMD EPYC 9V74 host the [short run](short.json.gz) used
500,000 calls per block on CPU 4 and the [long run](long.json.gz)
used 2,000,000 on CPU 2. Neither recorded CPU throttling. The
[report](report.py) pairs 16 blocks, reversing a shuffled order in
each successive pair, and takes the median of the ratios. Latency
histograms retain all 16,384 samples per case and use nearest ranks.
Callgrind counts use the difference between 1,000 and 500 calls divided
by 500. An allocator build counts requests and bytes over 2,000 calls.

**Next experiment.** Copy each prebuilt encoding into a reusable vector
immediately before merging. Compare that with reading the same bytes
directly while keeping the output observation unchanged. This will
test how much of the loss remains without the generated writer. Keep
the typed path separate and retain `relay` as an output control.
