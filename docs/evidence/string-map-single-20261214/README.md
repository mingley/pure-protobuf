# When does a generated map write fall behind Prost?

**With two 127-byte values, pbrs led at 4,096 prepared messages and
trailed at 6,144.** With two five-byte values it still led at 8,192.
This is the current generated writer at `6381e11`. Each iteration writes
a different, previously serialized message into a reused vector. The
batch size counts distinct messages on one CPU. It says nothing about
concurrent RPCs.

Run these reports from the repository root with Python 3. They read the
saved results without building or downloading anything.

```sh
study=docs/evidence/string-map-single-20261214
python3 -B "$study/batch.py"
python3 -B "$study/maps.py"
python3 -B "$study/timing.py"
python3 -B "$study/timing.py" --swap sharevalueedgereuse2
```

## The crossover on the unchanged generator

Each number is **Prost time divided by pbrs time**. Above one favors
pbrs. The [batch comparison](batch.py) reports the range of paired
medians across process CPU time and elapsed time for two independently
linked executables. These are local development measurements.

| Distinct messages | Short pair | 127-byte key | 127-byte value | 128-byte value |
| ---: | ---: | ---: | ---: | ---: |
| 2,048 | 2.102–2.163 | 2.072–2.184 | 2.020–2.054 | 2.018–2.051 |
| 3,072 | 2.129–2.156 | 2.018–2.067 | 1.932–2.038 | 1.994–2.042 |
| 4,096 | 2.071–2.175 | 1.882–2.047 | 1.818–1.840 | 1.885–1.908 |
| 6,144 | 2.005–2.029 | 1.009–1.664 | **0.900–0.978** | 0.973–1.094 |
| 8,192 | 1.787–1.820 | **0.880–0.917** | **0.729–0.755** | **0.809–0.894** |

Each input has two entries in field 8 and starts from shared bytes.
The short entries have three-byte keys and five-byte values.
Each column changes only the indicated length. The [raw observations](batch.json.gz)
use 16 randomized blocks with peer order reversed in block pairs.
The endpoints also crossed in the four-CPU comparison below.

**Next experiment.** Hold the number of measured writes at 8,192 and
cycle through 1, 512, 2,048 and 8,192 warmed messages. Keep both peers'
access order, wire bytes and output ownership matched. Compare with the
[short-value control](batch.py) before changing map storage. Batch
length currently changes both work duration and the number of live
objects. This result alone cannot identify the cause.

## Should we change the generator?

**Keep both trials out of production.** Using one loop reduced the
instruction count at two entries, but the timing results varied
across workloads. For two 128-byte values the ratio of current to
candidate time ranged from 1.048–1.076 at 2,048 messages and
0.888–1.031 at 8,192. The same writer also lost to Prost in every
8,192-message comparison with two 127- or 128-byte values. None of the
six original target cases reached 3× Prost across the measured runs.

The [timing report](timing.py) compares all three implementations
using 16 paired blocks, with the faster of the two Prost controls per
block. The first 20 cases use two batch sizes on different CPUs.
A ten-case follow-up swaps the CPU assignments and records 10,240
individual wall-time samples per case and executable on each CPU.
The tail samples use separate runs of 640 operations per block.
They include the clock overhead and measure a different working set
from the 8,192-message batches.

For example, in the follow-up on CPU 4, two 127-byte values took
185.39 ns of process CPU per write on the current generator and
193.55 ns on the unified loop in the larger batch. In the individual
samples the median was 80 ns for each, and p99 rose from 150 to
180 ns. The empty timer measured 20/31 ns at p50/p99. These samples
cannot support a production latency claim.

## Why use one loop?

All rows below show pbrs instructions for a checked second write into
a reused vector. These are local development measurements. Both
experimental builds share the same generated Rust and encode the tag
and length of each string together when both strings are shorter than
16,384 bytes.

| Input | Current | One pair inline, larger maps in a helper | One inline loop |
| --- | ---: | ---: | ---: |
| Shared, zero headers | 504 | 499 | 495 |
| Shared, one | [670](base/sharereuse1.svg) | [642](single/sharereuse1.svg) | [653](unified/sharereuse1.svg) |
| Shared, two | 826 | 838 | 800 |
| Shared, four | 1,138 | 1,134 | 1,094 |
| Shared, sixteen | 3,010 | 2,910 | 2,858 |
| Borrowed, one | 696 | 669 | 680 |
| Borrowed, two | 852 | 865 | 827 |
| Borrowed, four | 1,164 | 1,161 | 1,121 |
| Borrowed, sixteen | 3,036 | 2,937 | 2,885 |
| Field 16, two 127-byte values | 849 | 871 | 829 |

The first trial helped a single header but missed the four-header
targets and increased work by up to 2.59% for two. It stopped there.
The unified loop cut instructions by 2.30–5.05% on the six targets.
No case exceeded the 1% instruction limit. Allocations matched in
every case, including zero calls on both libraries' reused-vector paths.

Both trials removed 1,810 bytes of generated Rust over five call sites.
The first grew the executable code section by 2,288 bytes on both
links and the unified loop grew it by 1,808. Only the unified loop
advanced to timing.

## Why did the copy counters increase?

Both trials write the short string tag and length together through
`WireOut::extend_from_slice`. The current writer uses individual
`push` calls for one-byte fields. The [counter](../../../src/copy_counts.rs)
tracks slice emissions, including any header bytes that use that
path. A two-byte length already used a slice in the current code.

Each row below contains only one `Rpc.headers` entry with a three-byte
key. Every encoded buffer matched the input byte for byte. Two entries
doubled each count. The large-value fallback used the current writer's
encoding operations.

| Value bytes | Wire bytes | Current slice calls / bytes | Trial slice calls / bytes |
| ---: | ---: | ---: | ---: |
| 5 | 14 | 2 / 8 | 4 / 12 |
| 127 | 137 | 3 / 132 | 5 / 136 |
| 128 | 139 | 4 / 135 | 5 / 138 |
| 16,384 | 16,397 | 4 / 16,393 | 4 / 16,393 |

These counts describe the calls through the instrumented sink. They
cannot establish how many memory copies the optimized machine code
actually executed. Compare allocation counts separately.

## What the comparison checks

This is a local test of a **second write** using the public generated
bindings. Preparation parses the same bytes on each side, serializes
each instance once and checks decoded output with Prost. The measured
loop uses `encode` on a cleared vector or `serialize` and
`encode_to_vec` on a fresh vector. Only one measured call uses each
prepared message. See the [fixture and operation names](../string-map-output-20261214/README.md#what-did-the-write-include).
The new `edge` and `over` cases use 127 and 128 bytes respectively
for the key or the value. They exercise the first two string length
widths independently of the outer entry length.

We retained the six targets from the first experiment. These use
one, four or sixteen short headers at field 8 on shared and borrowed
inputs. Each target needs at least 2% fewer instructions on both
links. Allocations must match, and none of the 46 cases may regress
by more than 1%. The controls include zero and two headers, a two-byte
tag at field 16, fresh buffers and five packed copies of 300 without
headers.

The [collector](../packed-field-group-20261214/collect.py) subtracts
the Callgrind instruction count for 500 iterations from that for
1,000 and divides by 500. A second binary counts allocations and
requested bytes. The [report](comparison.py) checks both independently
linked copies of each build, labeled `old` and `new`. It rejects missing
cells, reused binaries, inconsistent allocation totals and differences
in allocation requests. Each `size.txt` gives the generated file size
and SHA-256, then the code section size of each whole timing executable.

## What passed on the current generator?

At [`a91fff0`](https://github.com/mingley/pure-protobuf/commit/a91fff0d4a45d96d6edad116d4d12edb03d4ea40)
the [official runner summary](conformance.json) records 5,631
binary/JSON and 909 text successes in each of two required passes
and the recommended pass. No cases were skipped. The pin is v35.1
through Edition 2023. Run `bash scripts/conformance.sh`, then
`bash scripts/regen-generated.sh --check` to verify all 13 bundled
bindings against that pin.

The [new consumer tests](../../../tests/proof/codec_benchmark/README.md#when-should-you-compare-exact-map-bytes)
also passed on both experimental writers. Only the unchanged generator
ran the official suite. No gRPC endpoint, reflection API or direct
C/C++ kernel comparison is covered here.

## Reproduce the comparison

Use a full checkout with `6381e11cbf7cf61a876e7aace970b5d20b91925b`
in history. This run used Linux x86-64 on an AMD EPYC 9V74 VM, Rust
1.100.0, Prost 0.14.4, `protoc` 35.1, GNU binutils and sed, Python 3
and Valgrind 3.24.0. Start at the repository root. The [setup
script](prepare.sh) creates a scratch consumer from that revision.
The [fixture changes](boundaries.patch) extend the previous
[generated caller](../string-map-output-20261214/maps.rs.inc).
Apply the [single-pair patch](single.patch) first. The [unified loop](unified.patch)
is a small diff against that trial. Keep both patches in scratch.

[repeat.sh](repeat.sh) rebuilds all three variants and prints the path
to the raw results. Supply four distinct available CPU numbers. The
example uses the assignments for this run.

```bash
bash docs/evidence/string-map-single-20261214/repeat.sh 4 2 1 3
```

To check how many writes the runtime counts, copy [the counter
test](copied.rs.inc) to `tests/proof/codec_benchmark/tests/copied.rs`
in a disposable checkout and run

```sh
cargo test --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml \
  --test copied --features pbrs/copy-counts -- --nocapture
```

Repeat with the candidate applied to that checkout. Use the [normal
proof commands](../../../tests/proof/codec_benchmark/README.md#check-a-map-edit-against-prost)
for the default and ordered map tests.
