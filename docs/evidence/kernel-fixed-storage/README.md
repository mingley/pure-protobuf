# Why the faster packed writer is on hold

**Keep the current encoder.** The [candidate](candidate.patch) improved large writes, but sizing a densely populated message took about 9–10 ns longer per call in a separate block measurement.

This local screen compares `d42169f4647127eea87e0ec180610470aba4e222` with a replacement of `src/runtime/encode.rs` only (SHA-256 `1b9a431cc300c31bf492b65a9ce6df65d9da2d09a9f47dfb8394d62163961c38`). Four adjacent slots share one buffer extension, preserving little-endian conversion and a scalar tail. Sizing skips unallocated repeated and map slots. The representation is unchanged.

[All measured controls](results.jsonl) · [Before](base.svg) · [After](final.svg) · [Prior peer run](base-peer.jsonl) · [Candidate peer run](final-peer.jsonl) · [Size controls](controls.jsonl)

## Writes

Median wall times in ns per call across 32 alternating pairs on an unchanged, already parsed message. Each write creates a fresh output.

| 256 values | Instructions before → after | p50 before → after | p99 before → after | Candidate CPU vs C upb, ns |
| --- | ---: | ---: | ---: | ---: |
| fixed32 | 5,879 → 4,475 | 326 → 250 | 346 → 261 | 238 vs 143 |
| fixed64 | 7,500 → 5,774 | 370 → 341 | 416 → 411 | 341 vs 172 |
| bool | 2,686 → 2,686 | 210 → 210 | 230 → 231 | 201 vs 251 |
| Mixed | 42,068 → 32,678 | 2,064 → 1,753 | 2,289 → 1,913 | 1,746 vs 777 |

The CPU column uses a separate [paired C comparison](../kernel-packed/upb-write/README.md) with 12 process pairs per input. Only bool led C upb. The saved baseline and candidate peer comparisons ran separately. The cgroup recorded no additional throttle time for the alternating Rust runs or size controls, and 7 ms across the candidate peer run. These are shared-host observations.

## Why hold it

All 72 messages matched the expected wire bytes. Allocation requests, requested bytes and frees stayed identical for size and write. The one-value mixed write used 0.8% more instructions. For sparse inputs the scalar size control fell from 38.8 to 21.7 CPU ns per call. The identical baseline executable measured 39.8 on the second arm.

For mixed messages with one item per repeated field, median wall time per size call in blocks rose from 61.6 and 62.3 ns on the duplicate baselines to 71.4 ns. At 256 items it rose from 62.1 and 63.4 to 71.3 ns. Unbatched varint sizing also slowed. Keep these controls when isolating the writer. A separate contiguous-storage prototype should include the costs of constructing, editing, reading and cloning each representation before proposing a layout change.
## Reproduce

Use the [packed kernel setup](../kernel-packed/README.md#replay), including `CPU`, `UPB_INCLUDE`, `UPB_LIBRARY` and protoc 35.1. The measured host used logical CPU 2 on Linux x86-64 with Rust 1.100.0 and [the same C upb archive](../kernel-packed/upb-write/README.md).

```sh
bash docs/evidence/kernel-fixed-storage/replay.sh
```

The [replay](replay.sh) uses the same [72 fixtures](../kernel-packed/cases.py) with the generated public Rust parser, size and write APIs and an independent C upb check. It applies the patch only in a temporary copy. Add `--verify` to omit timing. Four sets of eight alternating process pairs retain the per-run CPU, p50 and p99 in `samples`. These numbers include the per-call clock reads. The peer screen measures CPU across batches and takes no per-call clock readings. [Small](controls.jsonl) and [dense](dense.jsonl) size controls run the same prior binary twice and the candidate once in all six orders, with 512 blocks of 4,096 calls. The first block of measured calls follows 65,536 warmups.
