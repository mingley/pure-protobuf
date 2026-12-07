# A present empty child can copy its whole borrowed parent

A service that immediately reads small metadata can select eager storage for that field with `--pbrs_opt=boxed=.cases.Envelope.meta`. With a present empty `meta` and a 64 KiB UTF-8 body, the generated slice parser and field reads took 3.06 µs by default, 1.94 µs with the selector and 2.53 µs in Prost. The selector reduced requested heap bytes from 131,248 to 65,632. If the service forwards a large unread metadata field from shared input, the default can retain the original bytes. [Field selection guide](../../../guides/codegen.md#box-selected-nested-fields) · [Schema](../../../../proto/codec_cases.proto)

## Two shipping pbrs layouts and Prost

Each row is a complete parse of a fresh `Envelope`, reading metadata presence and its scalar ID and obtaining the body length, then dropping the message. Durations are median process CPU in ns on one host. Each heap cell gives successful allocation or reallocation calls and cumulative requested bytes from a separate instrumented run. The Prost input, generated schema and operation match the pbrs inputs. Shared cases charge the handle clone on both sides.

| Input and operation | Default, ns | Boxed, ns | Prost, ns | Heap calls / bytes, default · boxed · Prost |
| --- | ---: | ---: | ---: | --- |
| Slice, 8-byte body, empty metadata first | 98.9 | 59.4 | 36.4 | 2/168 · 1/80 · 1/8 |
| Slice, 8-byte body, nonempty scalar metadata | 111.8 | 58.1 | 37.4 | 2/168 · 1/80 · 1/8 |
| Slice, 4 KiB body, empty metadata first | 270.6 | 161.8 | 172.3 | 3/8,368 · 2/4,192 · 1/4,096 |
| Slice, 64 KiB body, empty metadata first | 3,057 | 1,936 | 2,529 | 3/131,248 · 2/65,632 · 1/65,536 |
| Same, empty metadata last on the wire | 3,109 | 1,895 | 2,688 | 3/131,248 · 2/65,632 · 1/65,536 |
| Shared, 64 KiB body, empty metadata first | 727 | 691 | 2,524 | 1/136 · 1/80 · 1/65,536 |
| Slice, 64 KiB body, nonempty scalar metadata | 3,096 | 1,894 | 2,696 | 3/131,248 · 2/65,632 · 1/65,536 |

Selecting `Envelope.meta` keeps the normal layout for `Node.child`. The ordinary two-nonempty-child slice input took 98.9 ns in the default profile, 98.0 ns in the selected profile and 28.2 ns in Prost. Prost also won both short-body slice cases. Reordering metadata and body preserves their logical values and their encoded output after parsing. [Consumer](consumer.rs) · [Timing, heap and per-operation checksums](observations.tar.gz)

## Forwarding the original bytes

The second fixture stores a 32 KiB known UTF-8 trace in the nested metadata. A service parses from shared bytes and immediately encodes the envelope. All operations produced the same **32,784 output bytes** and Prost decoded each output to the original message. The default segmented writer retained exactly 32,774 bytes at addresses inside the input allocation. Eager metadata shared zero output bytes in this sink.

| Parse and encode | Median ns | Heap calls / requested bytes |
| --- | ---: | --- |
| Default, segmented output | 503 | 5 / 318 |
| Boxed metadata, segmented output | 1,164 | 5 / 98,438 |
| Default, contiguous Vec | 1,102 | 2 / 32,920 |
| Boxed metadata, contiguous Vec | 1,113 | 2 / 32,864 |
| Prost, contiguous Vec | 1,970 | 3 / 65,560 |

The contiguous rows use equivalent output contracts across all three implementations. The two segmented rows use the same pbrs sink with buffered inline bytes and retained shared segments. Its buffer growth contributes to its total requested bytes. [Forwarding consumer and pointer check](forward.rs)

## Why the default copy happens

On a first ordinary lazy child, the generated parser calls `Wire::ensure(wire, data).window(s, e)` for validation and again for storage. For borrowed input with no backing yet, the first call allocates an Arc and copies the entire frame. The second call reuses that backing. When the child is present and empty, `window(s, e)` immediately returns static empty for both calls. The large sibling string can otherwise allocate only its own payload. With shared input the root Wire already exists. [Generated first-occurrence arm](https://github.com/mingley/pure-protobuf/blob/dc947413d2452968ac7ba366395cb272f5927753/src/codegen/parse.rs#L947) · [Private backing and empty window](https://github.com/mingley/pure-protobuf/blob/dc947413d2452968ac7ba366395cb272f5927753/src/lazy.rs#L173)

Two held generator experiments skipped backing creation for empty first occurrences. The first checked the range before obtaining a window. The second checked for existing backing first. Both kept the individual nonempty validation and storage windows. The earlier single-window optimization regressed complete nested reads. [Prior window trials](../README.md#earlier-trials-and-public-api-checks)

In both type placements the second experiment reduced the 64 KiB borrowed empty-metadata case by 35.5–38.5% across field orders and paired runs. At the same time it increased the short, nonempty metadata slice case by **7.5–10.5%**. Running the original source in both placements changed that control by −0.3% in each capture. The ordinary duplicate-child slice also increased 2.1–3.0% in the two placements. A low-level caller could observe a change to its backing slot. After an empty child followed by a malformed duplicate, both parsers returned an error at offset seven and preserved the partially merged child value three. The shipping parser left the original seven input bytes in the slot, while the trial left it empty. Nonempty first-child failures retained their original backing in both versions. The next implementation should preserve that caller-visible behavior while specializing the private backing used by the public slice parser. [Backing and partial-state control](backing.rs)

The later private slice-parser trial preserved the caller's backing slot in all
24 controls and removed one 64 KiB copy. Short inputs without a metadata field
took more CPU in both type placements, so the generated default stays in place.
[Results and reproduction](borrowed-prefix/README.md)

## Reproduction

The stock generator at the inspected `dc94741` source produced both profiles with protoc 35.1. The original output matches the archived fixture byte for byte. The local consumer reused a cached pbrs runtime from `8b95739`, Prost 0.14.4 and Rust 1.100.0 with ThinLTO. The lazy message and Wire implementation, merge macros and wire codec in use here match the inspected source. Later owned-map key conversions are outside these cases. The timing captures ran on shared logical CPU 3 of one Linux AMD EPYC 9V74. Two six-block captures rotated fields, reversed run order and rotated the three backends in each process. The private trials include exchanged type positions and an unchanged-source control. Code and host layout can affect timings across different executables. Independent-host qualification remains open. [Source, binary and data hashes](environment.json)

The consumer checks each of 20 messages through slice and shared entry points, exact cross-peer encoding, empty and nonempty duplicate orders, depth limits, partial merge errors, unknown fields and deliberately different retained versus transient bytes. The separate forwarding consumer checks wire equality and source addresses. Inspect all archived controls or rebuild with locked dependencies in a new scratch directory.

```sh
proof=docs/evidence/native-self-parse-20261207/empty-child-backing
python3 -B "$proof/report.py" --all
python3 -B "$proof/replay.py" /tmp/empty-child-proof --cpu 3 --measure
```

Add `--include-trials` to rebuild both held experiments, their swapped and unchanged controls and the low-level backing test. The replayer uses the earlier hashed default and Prost fixtures and reconstructs the boxed profile from its generated diff. Use `--generator /path/to/protoc-gen-pbrs --prepare-only` to verify both stock outputs using protoc without building the measurement binaries. [Replay script](replay.py)
