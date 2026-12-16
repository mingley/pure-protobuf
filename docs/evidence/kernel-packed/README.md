# Packed fields in Google-generated Rust messages

**UK-07a · local dev-loop · [Direct C upb comparison](upb-write/README.md)**

The kernel can calculate a packed bool or fixed-width payload's length from the element count. It writes the length prefix, reserves the payload in the output vector and emits little-endian values directly. Variable-width integers retain the temporary buffer. Nested messages and maps remain separate work under UK-07.

These local CPU times compare `02bdb9dc` with the change to `src/runtime/encode.rs` alone. Each call serializes an already parsed [Batch](packed.proto) into a fresh vector and drops it. All four write shapes used less CPU in each of eight pairs.

| Write shape | Median CPU ns, prior → changed | Heap requests | Requested bytes | Callgrind Ir, rounded |
| --- | ---: | ---: | ---: | ---: |
| 256 fixed32 | 719 → 375 | 10 → 2 | 3,075 → 1,035 | 12,265 → 5,878 |
| 256 fixed64 | 861 → 493 | 11 → 2 | 6,147 → 2,059 | 13,445 → 7,500 |
| 256 bool | 662 → 256 | 8 → 2 | 771 → 267 | 10,183 → 2,686 |
| Mixed, 256 of each fixed type | 6,517 → 2,385 | 64 → 7 | 50,803 → 31,915 | 88,732 → 42,076 |

`serialized_len()` for 256 fixed32 values took 573 → 88 CPU ns. Scalar and empty size controls rose by 5 and 3 ns in that initial series. Some tiny shapes also had higher p99. The largest instruction increase was seven on the two-value varint size control, 731 → 738 (+0.96%). C upb served as an independent wire oracle. This experiment measures one implementation change and establishes no speed ranking against other libraries or RPC stacks.

[Raw samples and all timed controls](results.jsonl) · [Before flame graph](base.svg) · [After flame graph](final.svg)

## What the checks cover

- [72 canonical inputs](cases.py) passed public `Parse`, `serialized_len` and byte-for-byte `serialize` in both Rust builds and [C upb decode and encode](peer.c) against the same generated MiniTable. Cases include explicit zero, negative zero, infinities, NaN payloads, signed values, wide tags and lengths around 128 and 16,384 bytes. Both runs used generated `rust_out` bindings and `pbrs` without default features.
- The [allocation check](check.py) uses a separate counting build, four repetitions per input and operation. It counts allocator requests including growth and sums requested sizes. None of the 72 cases increased in requests, bytes or frees. The suffix controls guard output growth when a bytes field follows a packed array. Variable-width controls include a ten-byte negative integer then ten small values.
- [21 timed inputs](instructions.py) cover write and size separately. Callgrind measures eight calls in `record_window`. [Timing](timing.py) alternates order over eight pairs on CPU 0. Each process warms up 1,024 calls then samples 16,384, or 4,096 for mixed-256 writes. `samples` records process CPU ns/call including measurement overhead, wall p50 ns and wall p99 ns in run order. The summary fields are medians across the eight runs. No parsing, fixture generation or allocator instrumentation occurs inside the timing window.

## Tiny size calls

The [separate batch check](control.py) moves the wall clock reads outside each block of 4,096 size calls. It shuffles all six permutations of the prior executable, the same executable again and the candidate for each input. After 65,536 warmups each run measures 1,024 blocks. [Raw controls](controls.jsonl) give total CPU ns per run and p50/p99 wall ns per block.

| Median CPU ns/call | Prior | Identical prior | Changed |
| --- | ---: | ---: | ---: |
| Empty | 36.80 | 34.19 | 33.46 |
| Scalar | 46.19 | 39.97 | 38.06 |
| 9-byte and 10-byte integers | 42.50 | 43.32 | 40.13 |
| Small then 9-byte and 10-byte integers | 43.08 | 43.71 | 42.12 |

The small size regressions did not repeat. Two runs of the same binary differed by over 6 ns in the scalar median, so these small differences are inconclusive.

## Replay

From the repository root, provide the [C upb 4.35.1-release build](../kernel-clone-20261207/README.md), `protoc` 35.1 and an offline cache of the locked Rust dependencies. This Linux x86-64 run used an AMD EPYC 9V74, Rust 1.100.0, glibc 2.41 and Valgrind 3.24.0. Set `CPU` to a quiet logical CPU. Both commands leave results in a printed scratch path.

```sh
export UPB_INCLUDE=/path/to/include UPB_LIBRARY=/path/to/liblibupb.a CPU=0
bash docs/evidence/kernel-packed/replay.sh
bash docs/evidence/kernel-packed/replay.sh --controls
cargo test --locked -p pbrs --no-default-features --lib --test upb_kernel
```

The [replay](replay.sh) takes the prior tree from `02bdb9dc225729ac5deb47cb9ce645f902c709a7` and substitutes only the working copy's `src/runtime/encode.rs`. The measured file had SHA-256 `2217baf00d049f47d323ccaa10047de68c7758d09e8092e3df57329f745a3b84`. The reference `liblibupb.a` had SHA-256 `428ee54f9a4a8dc6e666143510747b9c8e11d6dca4c9d51c4543d670c526fd7d`.
