# First write of 9–16 packed int64 IDs

PK-14s · [68e6b13](https://github.com/mingley/pure-protobuf/commit/68e6b1380b94834a4db0e820e4013f2251af6fa5) · Local generated Rust consumers · December 16, 2026

The first write of 16 small IDs used **five requests instead of six**.
Building the message and serializing it took 79.12 ns, close to Prost
at 77.39 ns. The setter alone still took about three times as long as
Prost. For performance beyond this local generated Rust consumer, see
the [benchmark overview](../../benchmarks/README.md).

| Operation | Before / after CPU ns | Prost ns | Paired Prost / after | Before / after instructions | Longer CPU change |
| --- | ---: | ---: | ---: | ---: | ---: |
| Build and serialize 9 IDs | 80.70 / 73.33 | 52.75 | 0.719× | 1,221 / 1,118 | −9.29% |
| Build and serialize 15 IDs | 83.27 / 78.58 | 73.62 | 0.930× | 1,321 / 1,218 | −5.82% |
| Build and serialize 16 IDs | 85.23 / 79.12 | 77.39 | 0.983× | 1,329 / 1,226 | −7.75% |
| Set 16 IDs, runtime count | 32.54 / 31.36 | 10.53 | 0.332× | 381 / 381 | +0.58% |
| Parse and drop 16 IDs | 49.95 / 49.60 | 116.88 | 2.345× | 535 / 535 | −0.05% |

Times are medians from [16 blocks](refined/paired.csv.gz). The paired
ratio divides Prost CPU by pbrs CPU in the same trial executable and
block. The last column uses [24 longer blocks](refined/controls.json)
and a [second set of controls](refined/recheck/controls.json).
All 23 longer comparisons stayed within the 1% regression limit.
Parsing two runs of eight and appending to 16 cost 3.06% and 3.33%
more CPU in short blocks but 0.76% and 0.36% more in longer blocks.
[Instruction and allocation counts](refined/new.json) match
[baseline](refined/base.json) for parsing 16 or 256 IDs. The linked executable
can affect timing. Even the unchanged Prost parse of 256 IDs moved
from 741 to 914 ns between binaries.

## After editing one value

[The edit controls](refined/mixed/mixed.json) exercise the same packed
writer without paying for construction on each iteration. Prost takes
one request in all nine edit cases. Each pbrs case saved one or two.

| IDs | Requests before / after | Requested bytes before / after | CPU change | CPU wins |
| --- | ---: | ---: | ---: | ---: |
| 16 one-byte values | 3 / 2 | 42 / 34 | −11.38% | 23/24 |
| 16 two-byte values | 4 / 3 | 90 / 82 | −6.90% | 21/24 |
| 16 nine-byte values | 6 / 4 | 426 / 399 | −6.13% | 22/24 |
| 16 negatives | 6 / 4 | 473 / 443 | −9.38% | 23/24 |
| 16 mixed, every third ID negated | 5 / 3 | 183 / 159 | −22.31% | 24/24 |

## Where the allocation occurs

Before the change, assigning `0..16` to the packed field and immediately
serializing the message took six allocation requests in the counted build.
The setter accounted for three of those. The first write allocated eight
bytes, grew the buffer to sixteen and allocated the final output.
The [previous experiment](../packed-inline-20261216/README.md) explains
why changing the generated setter itself needs separate parser controls.

The [first patch](first/candidate.patch) skipped the eight-byte request
when all of the first nine values needed at most eight bytes each.
Each value needs at least one byte, so the earlier writer would always
grow at least once and could never grow past sixteen on that first expansion.
When a value needs nine or ten bytes that reasoning breaks. For example,
eight zeros followed by −1 require 18 bytes, and starting at sixteen
would grow to 32 instead of 18.

The initial patch made the first write of 16 small IDs 9.59% cheaper by
process CPU in [24 longer blocks](first/controls.json). It also spent
1.70% more instructions and 2.06% more CPU editing and re-encoding 16
nine-byte IDs. The [mixed edit](first/recheck/controls.json) spent 1.19%
more CPU. We held this patch. The short setter and two-segment parse
moved +2.58% and +2.11% in the first pass but −1.10% and −0.68% in
longer blocks.

The [refined patch](refined/candidate.patch) sends those wider values
through the existing growth estimate for longer lists. It keeps the
same capacity as the scalar writer, including when nine- or ten-byte
values straddle a growth boundary. The test compares bytes and capacity
across 8,640 combinations of lengths 8–17, split positions and signed
values. Buffers with existing capacity keep the original path.

## Scope and replay

Both trials start at [574b01d](https://github.com/mingley/pure-protobuf/commit/574b01d915c824591d25639a51a794d9dba575d5).
[Source and binary hashes](refined/build-hashes.txt) identify the refined build.
The [baseline hashes](base-hashes.txt) include both generated modules, drivers
and the Cargo lockfile. The [construction driver](../packed-split-20261216/prep.sh) checks the
public APIs against Prost 0.14.4 before measurement. The [edit driver](../packed-output-20261212/encode.rs)
checks generated messages after changing the first value and serializing
again. A request counts an allocation or reallocation at its new size.
These totals come from separate instrumented builds. Callgrind counts
the difference between 500 and 1,000 operations in the construction
driver and between 1,024 and 2,048 in the edit driver.

We reused the same generated Rust modules and locked dependency artifacts
as the [setter comparison](../packed-setter-20261216/README.md), then
compiled each runtime from its pinned source with `rustc`. The
[build script](build.sh) uses `std`, `json`, `reflect` and `text`, opt-level
3, one codegen unit and thin LTO for the consumer. The full survey uses
other features and a different executable. The operating system was
Linux x86-64 and the compiler was Rust 1.100.0. Process CPU and elapsed
samples ran on CPU 2 of a shared AMD EPYC 9V74 with no cgroup throttling. The 16-block captures alternate
arm order. The 24-block checks balance all six orders of two identical
baseline processes and one trial, reporting the median change from each
pair of baseline times.

From this directory run `bash replay.sh` to check both saved captures.
To rebuild on Linux with the [usual tools](../packed-split-20261216/README.md#replay),
GNU ar and cached locked dependencies, choose an idle CPU and a fresh
scratch path. Replace `refined` with `first` to replay the held version.

```sh
taskset -c 2 bash replay.sh "$(mktemp -d)/fresh" refined
```
