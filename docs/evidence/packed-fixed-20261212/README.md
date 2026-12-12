# Writing a packed fixed32 field in Rust

## Reuse a buffer when sending several messages

Use `serialize()` when the caller needs a separate vector. If a loop
can finish using each result before writing the next one, `encode`
appends to an existing vector. Clear it between messages to keep its
capacity without concatenating the payloads.

```rust
use pbrs::{Parse, Serialize, gencode::TestAllTypesProto3};

fn main() {
    let mut message = TestAllTypesProto3::new();
    message.set_packed_fixed32(0..4);
    let mut out = Vec::new();

    message.encode(&mut out).unwrap();
    let first = TestAllTypesProto3::parse(&out).unwrap();
    assert_eq!(first.packed_fixed32().get(0), Some(0));

    // Once the first payload has been consumed, reuse its storage.
    out.clear();
    message.packed_fixed32_mut().set(0, 42);
    message.encode(&mut out).unwrap();
    let edited = TestAllTypesProto3::parse(&out).unwrap();
    assert!(edited.packed_fixed32().iter().eq([42, 1, 2, 3]));
}
```

`serialized_len()` can prepare the field's packed bytes. Call it when
you need an exact length, and recompute it after edits. If you are
measuring the cost of a first write, include any sizing your application
does. With a known reusable capacity you can just call `encode`.

## First write cost

**Dev-loop, December 12, 2026.** On
[`fe801e9`](https://github.com/mingley/pure-protobuf/commit/fe801e946dcb4f86c56c88c043fecc24601c488b)
Prost used less median CPU in **all eight** construction-plus-write
cases with the default allocator. Of 40 cases, 16 reached the 3× target
on both CPU and elapsed time in every pair. Those were 13 repeated
writes and three first writes of parsed messages into reused output.
No first write of a newly built field reached that bar.

The [packed field](../../../src/packed.rs) can reuse a parsed run's
wire bytes. After `set_packed_fixed32` it holds values instead. The
first request for packed bytes fills a second vector, cached until an
edit. With a preallocated output buffer this still costs one extra
allocation of exactly 1,000,000 or 5,000,000 bytes. In the sizing
control `serialized_len()` alone made that allocation, followed by
zero allocations in `encode`. Prost wrote into the reusable buffer
without allocating. Both allocated the final vector for owned output.

The table shows the median of eight **paired Prost CPU time / pbrs CPU
time** ratios. Above 1 favors pbrs. The first two sizes match
`packed_fixed_1mb` and `packed_fixed_5mb` in the benchmark. The last
two cover the [contract's binary sizes](../../benchmark-contract.md).
All sizes exclude tag and length.

| Input and operation | Output | 1 MB | 5 MB | 1 MiB | 5 MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| Build and write | owned | 0.66× | 0.80× | 0.94× | 0.88× |
| Build and write | reuse | 0.42× | 0.48× | 0.54× | 0.48× |
| Built first | owned | 0.59× | 0.72× | 1.02× | 0.82× |
| Built first | reuse | 0.53× | 0.63× | 0.83× | 0.64× |
| Built repeat | owned | 6.33× | 3.34× | 6.19× | 3.36× |
| Built repeat | reuse | 7.80× | 5.67× | 7.51× | 5.18× |
| Parsed first | owned | 1.20× | 0.97× | 1.82× | 1.00× |
| Parsed first | reuse | 7.01× | 4.86× | 7.39× | 4.85× |
| Parsed repeat | owned | 6.21× | 3.32× | 6.27× | 3.44× |
| Parsed repeat | reuse | 7.64× | 5.33× | 7.63× | 5.37× |

## Why check the allocator

For 5 MB, the first write after the setter into reused output took
**1,284.1 µs for pbrs and 813.5 µs for Prost** in median CPU time.
Repeating on an unchanged message took 154.3 and 872.1 µs. The
paired CPU ratio for those repeated writes reached 5.67×. That
result does not describe applications sending a new batch every time.

As a sensitivity check, the child processes repeated the decimal
sizes with `GLIBC_TUNABLES=glibc.malloc.mmap_threshold=16777216:glibc.malloc.trim_threshold=33554432`.
The same first write took **322.0 and 808.1 µs**, respectively.
Median minor faults per pbrs process fell from 24,440.5 to 5,127.
Allocation counts and bytes stayed the same across all 20 common
cases. This changes the timing conclusion without changing the code.
Keep both runs when testing an optimization. The control neither
isolates the cause of each fault nor establishes suitable settings
for a production process.

## What counts as a write

[The general benchmark](../../../bench/src/main.rs) creates reference
bytes by serializing the constructed message before timing `ours_enc`.
Its `ours_fresh_enc` times inputs prepared by parsing those bytes. Both
are useful controls. Neither times the first write after the setter.

[This consumer](fixed.rs) compares the bundled pbrs generated
`TestAllTypesProto3` against the [Prost 0.14.4 peer](../../../bench/src/peer_gen/prost14_tat.rs).
Both use Google's [same schema](../../../tests/frontend_corpus/proto/protobuf/google/protobuf/test_messages_proto3.proto)
at protobuf v35.1, with a single run of field 81 containing `0..n`.

- **Fresh** times construction, filling the field and writing it once.
- **Built first** constructs a separate message before each timed write,
  with no getter, sizing or serialization during preparation.
- **Parsed first** prepares each message using `parse` or `decode` on
  the same validated wire bytes. Parsing and reading values are outside
  the timer. This measures forwarding after parse.
- **Repeat** reuses the same unchanged message after one warm write.
- **Owned** returns a new `Vec<u8>` via `serialize` or `encode_to_vec`.
  **Reuse** calls each peer's `encode` on an empty vector whose storage
  was filled once using the independent fixture size. Clearing the
  buffer, verifying bytes and dropping outputs and messages happen
  outside timing in both cases.

An independent encoder emits the field key, length and little-endian
values. Every write must match all bytes. Separate checks cross-decode
both outputs, read every element and edit the first value after a
round trip. The peers reject an incomplete fixed32 and a truncated
field. Controls include empty input and the 127/128 and 16,383/16,384
length transitions. `protoc` independently encodes and decodes four
values with the full schema. Only the Rust peers check the large inputs.

## Reproduce

From a checkout with the base commit, run these commands to inspect
the saved [default](samples.csv) and [allocator control](heap.csv)
captures without building anything. Add `--json` for per-case results
and counts of pairs reaching 3×.

```sh
d=docs/evidence/packed-fixed-20261212
python3 -B "$d/compare.py" "$d/samples.csv"
python3 -B "$d/compare.py" --heap "$d/heap.csv"
```

To rebuild on Linux with glibc, use Bash, Git, GNU coreutils, Rust,
Python 3.11+ and `protoc`. The [script](replay.sh) needs a new output
directory. It exports the pinned revision, checks the schema digest,
reuses the [proof consumer's](../../../tests/proof/codec_benchmark/src/main.rs)
clock and allocator, checks registry versions against that consumer's
lockfile, builds separate binaries, runs the checks and compiles this
page's example. It leaves CSV totals and JSON summaries in the output
directory. Cargo can run offline with the locked crates cached.

```sh
bash docs/evidence/packed-fixed-20261212/replay.sh /tmp/pbrs-fixed-run
```

The local run used rustc 1.100.0, thin LTO, one codegen unit, debug
level 1, protoc 35.1, glibc 2.41 and an AMD EPYC 9V74 Linux x86-64
worker with a four-CPU quota. The host was shared and unpinned.
[Collection and analysis](compare.py) use one process per peer per
case, eight pairs with alternating order and shuffled cases, and one
discarded warm write per process. Each timed process writes
`floor(40 MiB / payload bytes)` messages. CPU uses the process clock
and elapsed time uses `Instant`, both read around individual writes.
A separate counting build processes `floor(10 MiB / payload bytes)`
messages. Counts include successful allocations and reallocations at
the requested size. They exclude retained capacity from setup.
Process-wide minor faults include startup, input preparation,
warmup and verification. They cannot isolate faults inside a write.

## Next experiment

Remove the extra packed buffer for **newly built** fixed-width fields
in an isolated trial. [The previous byte-view trial](../codec-profiles.md)
introduced unsafe code and showed no stable win. Check both allocation
and speed on the first write before considering a production change.
`PackedCodec` accepts safe custom implementations, so `MEMCPY_SAFE`
alone cannot justify casting an arbitrary element slice. Keep the
built-in type and endianness checks, custom codecs, overflow checks,
float bit patterns, mutation, short fields and parsed forwarding as
controls. Require conformance and the repository's safety checks.
Direct upb C and generated C++ comparisons, controlled-host tails,
other field types and full workload coverage remain open.
