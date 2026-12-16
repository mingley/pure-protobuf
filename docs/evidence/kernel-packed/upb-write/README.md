# Packed re-encode against C upb · dev-loop

The Rust kernel took less CPU in all 12 bool pairs and more in every fixed32, fixed64 and mixed pair. **None reached the [1.5× kernel target](../../../benchmark-contract.md#71-protobuf-wire-kernel).** The mixed message carries 256 of each fixed type plus a scalar, packed integers and a bytes field.

| Parsed Batch | Wire bytes | C upb ns/write | pbrs ns/write | Paired C upb / pbrs CPU |
| --- | ---: | ---: | ---: | ---: |
| 256 fixed32 | 1,027 | 140 [139–144] | 321 [319–322] | 0.436 [0.434–0.444] |
| 256 fixed64 | 2,051 | 166 [165–168] | 429 [426–446] | 0.387 [0.371–0.390] |
| 256 bool | 259 | 242 [241–256] | 208 [196–215] | 1.195 [1.163–1.234] |
| Mixed | 9,512 | 784 [769–832] | 2,281 [2,168–2,374] | 0.352 [0.338–0.362] |

Medians and 95% percentile intervals use 10,000 bootstrap resamples of the [12 process pairs per input](peer.jsonl). Ratios above 1 favor pbrs. The seeded shuffle put each encoder first six times per input. The [report](peer.py) also shows ratios by order.

## What ran

- The [same generated schema](../packed.proto) and 72 [wire inputs](../cases.py) passed byte-for-byte checks in both implementations. [C upb 35.1](peer.c) builds the MiniTable from the descriptor that `protoc` generated for Rust. [Rust](write.rs) uses the generated public `Serialize` API with pbrs default features disabled. Both parse once and repeatedly serialize an unchanged message. Each write creates and drops its own output, a C arena or Rust vector. Neither copies into an additional destination.
- Each process warms up 8,192 times and reads `CLOCK_PROCESS_CPUTIME_ID` around a batch of 262,144 writes or 65,536 mixed writes. Both expose the output to an optimization barrier and verify the aggregate length. [Earlier timings](../README.md) include per-call wall clock sampling. Compare peers within this run.
- This short screen used CPU 0 on one shared Linux x86-64 AMD EPYC 9V74 host, glibc 2.41, GCC 14.2, Rust 1.100.0 and the [same pinned C archive](../README.md#replay). The cgroup throttle count and duration stayed unchanged. Dedicated-host qualification, other architectures, C++, first encode and RPC performance remain open.

The next comparison should isolate repeated-field storage. On little-endian machines [C upb packs contiguous fixed values in one call](https://github.com/protocolbuffers/protobuf/blob/v35.1/upb/wire/encode.c#L346-L375). [Rust arrays](../../../../src/runtime/layout.rs) store `FieldKind` slots and the [encoder](../../../../src/runtime/encode.rs) extracts each value. Check mutation, reads and clone costs alongside any storage change.

## Replay

Report the saved measurements from the repository root with Python alone. For local verification and timing, follow the [parent setup](../README.md#replay) for `UPB_INCLUDE`, `UPB_LIBRARY`, `CPU` and `protoc` 35.1. The [script](replay.sh) pins `02bdb9dc` plus the `5c3928b` encoder.

```sh
d=docs/evidence/kernel-packed/upb-write
python3 -B "$d/peer.py" --report "$d/peer.jsonl"
bash "$d/replay.sh"
bash "$d/replay.sh" time
```
