# How much memory does a descriptor set need?

For a service that reuses a schema, [keep the pool and message descriptors](../../guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors).
Loading Channelz for the first time retained **477 KB with pbrs and 672 KB
with prost-reflect**. Reloading the same bytes made zero allocator requests
with pbrs. The tradeoff is that dropping the handle left the schema cached.

Dev-loop · December 15, 2026 · [pbrs `2d78c9d`](https://github.com/mingley/pure-protobuf/commit/2d78c9d5b2e4912a5c9826532becc2359502a00c) · [Consumer `3ffe880`](https://github.com/mingley/pure-protobuf/commit/3ffe880281a68d162ffe1c46f5d3392860ac9d2a) · prost-reflect 0.16.5

## First load, drop and reload

Each row starts a fresh process. Both libraries receive identical bytes.
The [consumer](load.rs) measures allocator requests and requested heap bytes
still held after each step. The input buffer is outside the count. Reload
reports additional bytes after dropping the first handle.

| Schema | Library | First requests | First bytes held | After drop | Reload bytes |
| --- | --- | ---: | ---: | ---: | ---: |
| [Channelz](../../../pbrs-grpc/proto/channelz.fds) | pbrs | 3,159 | 477,244 | 477,244 | 0 |
| Channelz | prost-reflect | 10,706 | 671,792 | 428,679 | 243,113 |
| [gRPC test](../../../pbrs-grpc/proto/grpc_testing_test.fds) | pbrs | 2,768 | 172,883 | 172,883 | 0 |
| gRPC test | prost-reflect | 9,952 | 581,772 | 428,679 | 153,093 |
| Google proto2 and proto3 | pbrs | 8,489 | 1,434,649 | 1,434,649 | 0 |
| Google proto2 and proto3 | prost-reflect | 17,552 | 1,108,527 | 428,679 | 679,848 |
| [Full Google bundle](../../../vendor/google/conformance_fds.bin) | pbrs | 19,286 | 3,275,792 | 3,275,792 | 0 |

The pbrs [cache](../../../src/dynamic.rs) stores a copy of the input and
the parsed pool for the process lifetime when the selected slot is free.
Different bytes competing for an occupied slot can require a fresh parse.
The fixed 428,679 bytes left by prost-reflect were counted once per process.

The pinned prost-reflect build panicked while decoding the full 13-file bundle,
which includes Editions. For the paired Google rows, both libraries load the
same first nine complete records (31,431 original bytes). The [build script](build.sh)
checks the digest. No peer measurement is available for the full bundle.

In a separate test, registering owned copies of each root message used
300,093 bytes for Channelz and 71,689 for the gRPC test. Both came back
on drop. That operation shares child links with the source pool and omits
file, service and extension indexes, so it cannot replace a full file load.

## Where the space goes

Of the 51 Channelz messages, 37 have one or two fields. We copied all three
public maps on each descriptor and compared them with [private sorted slices](index.rs)
holding the same keys and owned values. We counted each linked descriptor once
by pointer, including shallow copies that share a root's name.

| Schema | Roots | Fields on roots | Extra linked descriptors | Map copies, bytes | Slice copies, bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Channelz | 51 | 152 | 27 | 406,883 | 116,203 |
| gRPC test | 14 | 44 | 7 | 95,267 | 29,771 |
| Google proto2 and proto3 | 91 | 484 | 82 | 1,256,705 | 470,529 |
| Full Google bundle | 199 | 1,126 | 179 | 2,872,683 | 1,103,579 |

The Google field totals include 9 and 24 extensions respectively.
For each paired file we verified the per-message field and extension numbers,
including map entry types. The CSV separates root and linked copies and the
number, protobuf name and JSON name indexes. These are measured heap costs
of **independent copies**. The original pool stays live throughout.

The number map alone used 346,147 bytes for Channelz, down to 95,531 in
the private copy. The cost varies sharply with field count. With 0, 1, 11
and 12 fields, all three maps together used 0, 4,590, 4,818 and 14,268 bytes.
The slices used 0, 446, 4,914 and 5,364 bytes. At 11 fields the maps were smaller.

## Why keep the public maps?

Channelz JSON lookup took **32–34 ns of CPU with the public maps and
59–75 ns with sorted slices** across two builds and two CPU placements.
The first build on CPU 4 illustrates the tradeoff.

| Channelz lookup | Layout | CPU ns | p50 ns | p99 ns | Instructions |
| --- | --- | ---: | ---: | ---: | ---: |
| Field number | Maps | 5.53 | 30 | 50 | 84 |
| Field number | Slices | 6.54 | 30 | 41 | 77 |
| Protobuf name | Maps | 25.58 | 40 | 80 | 262 |
| Protobuf name | Slices | 34.09 | 60 | 100.5 | 300 |
| JSON name | Maps | 33.87 | 50 | 90 | 442 |
| JSON name | Slices | 73.76 | 90 | 175.5 | 561 |

[JSON lookup profile for maps](maps.svg) · [Profile for slices](flat.svg)

Replacing the three public `BTreeMap` fields on `MessageDescriptor` would
break callers that construct or mutate them directly. A second index would
add storage and could become stale. The trial only compares immutable
snapshots. It checks lookup precedence on aliases, bracketed extensions,
name collisions and missing fields, plus clone isolation after replacement.

A smaller opportunity showed up in both builds. Every failed
`field_by_name("__unknown__")` allocated twice for 22 bytes. This lowercase
name has no package prefix. The current fallback lowercases the whole name
and then lowercases the same short name. The next experiment is to avoid
that repeated work while preserving lookup order.

## Replay or rebuild

From the repository root, Python 3.10 or newer with assertions enabled
can replay both captures without compiling Rust.

```sh
ev=docs/evidence/reflection-field-maps
python3 -B "$ev/results.py"
python3 -B "$ev/results.py" --folder "$ev/rebuild"
python3 -B "$ev/test_results.py"
tables=$(mktemp -d)
for table in types lookups parses; do
  python3 -B "$ev/results.py" --csv "$table" > "$tables/$table.csv"
done
echo "$tables"
```

To capture a new run on Linux, use Rust 1.100, protoc 35.1, Valgrind
3.24 and a checkout with the pinned source in its history. The driver
uses CPUs 0–4 and the [locked consumer](../reflection-person-20261207/consumer.lock).

```sh
ev=docs/evidence/reflection-field-maps
work=$(mktemp -d)
bash "$ev/build.sh" "$work/run"
python3 -B "$ev/results.py" --folder "$work/run"
```

Each build ran four blocks on CPU 4 and four on CPU 3 of an AMD EPYC
9V74 with a four-CPU quota. Maps ran first in blocks one and four, slices
in blocks two and three. The driver permutes keys deterministically, checks results,
warms the indexes, then times 65,536 lookups on the process CPU clock.
Per-call p50 and p99 include clock overhead on 4,096 separate wall-time
samples. Each column reports the median of four blocks. Callgrind and
allocation counts use separate batches of 4,096 on CPU 4. The lookup
and mixed parse runs recorded zero cgroup throttling.

The [20 parse controls](../reflection-short-read/README.md) use the unmodified
reader with one and four workers. For eight alternating descriptors, one
reader took 115–116 ns of CPU per packed ID and 519–552 ns per nested read.
The peer in the same consumer took 120–121 ns and 383–464 ns respectively.
The compact layout only ran in the lookup comparison. No end-to-end parser
speedup follows from these results.
