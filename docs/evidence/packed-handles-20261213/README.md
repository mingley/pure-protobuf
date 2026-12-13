# Why can parsing win while reading loses?

**PK-04x · dev-loop.** On a shared input with 16 IDs, pbrs parsed and
dropped a single packed field in 87–88 ns of CPU. Prost took 123–124 ns.
When the application read the IDs, the comparison reversed. The full
operation took **184–185 ns in pbrs and 120–123 ns in Prost**.

Use a full read to choose a decoder for an application that consumes
the values. For a service that forwards messages, measure encoding too.
Run this from the repository root to inspect both builds without compiling.

```sh
bash docs/evidence/packed-handles-20261213/replay.sh
```

## Where the work happens

At [`9a0e0cc`](https://github.com/mingley/pure-protobuf/commit/9a0e0cc7f6b8a4b48bbcfb5cc5f05fdcf5b328be),
the 16 signed 64-bit IDs use 57 payload bytes. Four negative values
take ten bytes each. A single packed field lets pbrs validate immediately
and defer decoding to the first getter. Splitting the IDs across eight
fields forces decoding during the merge. Prost 0.14.4 decodes eagerly.

The table shows median batch CPU ns per operation for the baseline
on CPUs 4 and 2, followed by allocation requests and total requested
bytes per operation. Both peers use the same pre-shared `Bytes` input.

| Operation | pbrs CPU | Prost CPU | pbrs requests / bytes | Prost requests / bytes |
| --- | --- | --- | --- | --- |
| Clone and drop one handle | 3.89 / 3.94 | 3.90 / 3.94 | 0 / 0 | 0 / 0 |
| Parse one field and drop | 87.60 / 87.12 | 124.01 / 122.97 | 1 / 104 | 3 / 224 |
| First read of one field | 135.82 / 135.89 | 3.39 / 3.25 | 3 / 224 | 0 / 0 |
| **Full read of one field** | **183.71 / 184.91** | **123.02 / 120.12** | 4 / 328 | 3 / 224 |
| Parse eight fields and drop | 271.80 / 269.28 | 161.49 / 163.22 | 4 / 328 | 3 / 224 |
| First read of eight fields | 4.85 / 6.32 | 3.57 / 3.16 | 0 / 0 | 0 / 0 |
| **Full read of eight fields** | **261.17 / 258.01** | **164.40 / 162.01** | 4 / 328 | 3 / 224 |

Do **not** add the rows. The [first-read probe](diagnostics.rs)
prepares a batch of fresh messages, visits each once and drops the
batch after timing. Keeping the whole batch live changes cache and
allocation behavior. The parse-only and full-read loops each clone
one handle, parse a new message and drop it inside the timer. The
full read also iterates over all IDs and sums them with wrapping
arithmetic. The input-only probe uses the same code for both peers.

## Should the final field take the parser's handle?

**Keep the existing runtime.** The [experiment](trial.patch) gave
only a temporary parser slot permission to transfer its handle. A final
packed run could advance that handle to the payload while keeping the
root length for the [retention rule](../packed-share-20261213/README.md).
The [owner checks](owners.json) still released the 1,025-byte and
64 KiB inputs before the getter and shared the 1,024-byte input.

The [Callgrind counts](profiles/calls.json) show one clone/drop pair for
the input-only control. In the full read, the caller, generated merge
loop and field window each clone once.

| Shared full read | Clone/drop pairs before → trial | Simulated instructions before → trial | Baseline CPU / trial CPU |
| --- | --- | --- | --- |
| One field | 3 → 2 | [2,725](profiles/sharesingle16/base-1000.svg) → [2,669](profiles/sharesingle16/trial-1000.svg) | 0.978 / 0.994 |
| Eight fields | 3 → 3 | [4,253](profiles/shareeight16/base-1000.svg) → [4,264](profiles/shareeight16/trial-1000.svg) | 1.006 / 0.989 |

The trial saved 2.06% of simulated instructions on the one-field
read but lost 24 of 32 CPU pairs. Its one-field parse-only control
lost all 32 pairs. Allocations were unchanged. Three full reads slowed
by over 1% in both captures on at least one clock. All had two fields
(16 IDs on slices, 16 and 256 IDs on shared input). The unchanged
Prost links moved by over 2% in 7 and 8 of 14 cases. This limits
attribution. The trial missed the [acceptance rule](../../plan/world-class/README.md#scoreboard).

Both builds lost all six 16-ID full reads. **0/14** reached 3×
against the faster linked Prost on median CPU and elapsed time in
both captures. These 14 cases repeat the [shared-input matrix](../packed-share-20261213/README.md).
The five diagnostic operations are excluded from the total.

## Tail latency for 16 IDs

Cells are baseline p50 / p99 elapsed ns for the full read, including
clock overhead of 20 / 31 ns on each CPU. Each cell uses nearest ranks
over 16,384 warm reads. The two-field and 256-ID controls have batch
timing only in this study.

| Input | Fields | pbrs CPU 4 | Prost CPU 4 | pbrs CPU 2 | Prost CPU 2 |
| --- | ---: | --- | --- | --- | --- |
| Shared | 1 | 191 / 231 | 130 / 151 | 200 / 260 | 130 / 150 |
| Shared | 8 | 270 / 301 | 170 / 191 | 270 / 291 | 170 / 191 |
| Slice | 1 | 160 / 191 | 130 / 160 | 160 / 201 | 130 / 151 |
| Slice | 8 | 260 / 280 | 150 / 190 | 251 / 281 | 150 / 241 |

## Verify or rerun

The [storage tests](../../../tests/repeated_storage.rs) at
[`1bebfeb`](https://github.com/mingley/pure-protobuf/commit/1bebfebeea80c365b9f31ef5b428524713155c5d)
count through the first read for one and eight runs of **one-byte**
values. They also reuse a caller-supplied wire after a valid final field,
an empty field, a truncated varint and an unterminated group. Removing
the temporary-slot guard in a scratch checkout failed that test. Use
separate target directories for scratch builds and the checkout under test.

```sh
cargo test --locked -p pbrs --test repeated_storage
cargo +1.85.0 test --locked -p pbrs --test repeated_storage
```

To collect fresh samples, keep `79fc7ff` and `9a0e0cc` locally and choose
a second allowed CPU other than the highest. We used shared Linux on
AMD EPYC 9V74, Rust 1.100.0, protoc 35.1, Python 3.12, GNU patch and
Valgrind 3.24.0. The [builder](build.sh) reuses the previous ownership
consumer, verifies its [extended fixture](sources.sha256) and applies
the experiment only in the output directory. Release builds use thin
LTO and one codegen unit.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/packed-handles-20261213/replay.sh "$work/run"
```

The [report](report.py) checks [paired batches](paired.csv.gz),
[latencies](paired-tails.json.gz) and [build hashes](paired.json)
against a second CPU with [four times longer batches](long.csv.gz),
[new latencies](long-tails.json.gz) and [the same executables](long.json).
Each capture has 16 paired blocks and recorded zero cgroup throttling
during batch collection. Allocation counters use separate builds.
Callgrind uses 500 and 1,000 iterations. The instruction totals subtract
fixed overhead. No runtime change or new conformance qualification
comes from this experiment.

**Next experiment.** The [lazy getter](../../../src/packed.rs) grows
a vector three times for this 57-byte payload. Compare a bounded initial
reservation on the first read only, with controls at 40, 41, 80 and
81 bytes. After 40 bytes at least five varints must be present. Include
16 one-byte IDs, exact-width pairs, edits and split reads. Preserve the
[earlier medium-list controls](../packed-reserve-20261211/README.md)
and compare full reads before considering a runtime change.
