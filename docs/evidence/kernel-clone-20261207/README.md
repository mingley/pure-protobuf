# Google-generated message deep copies in the Rust protobuf kernel

At commit `2f343bbb`, cloning a generated message with a single 1,024-byte string was **1.61–1.67× as fast** as the preceding Rust kernel on this host. Replacing the same field eight times before cloning increased that speedup to **4.36–4.43×**. Both sources held the same final string. The new kernel copies the live value once, reuses destination slot and presence capacity, and releases old destination string owners after it has read each source pointer. The production diff and generated entry point identify precisely what changed. [Runtime change](https://github.com/mingley/pure-protobuf/commit/2f343bbb052f8c63de102955f5bdf50349e626e2) · [Measured Rust consumer](rust/main.rs)

**All five shapes remain below the 1.5× target against both native Google peers.** The Rust candidate's paired median CPU ratios against C upb ranged from 0.66× on the empty message to 0.99× on the four-node chain. Against full C++ protobuf they ranged from 0.30× on that chain to 0.88× on the empty message. The recursive C upb comparison crossed parity between halves of the repeat capture. The candidate won 6 of 16 CPU blocks in the first capture and 7 of 16 in the repeat. [CPU, wall, paired halves and wins for every shape](results.md)

| Generated source | Baseline / candidate CPU, first and repeat | Rust heap requests and bytes per clone, baseline → candidate |
|---|---:|---:|
| Empty | 1.05× / 1.04× | 2 and 208 → 2 and 208 |
| Six scalars, 23-byte wire | 1.33× / 1.27× | 6 and 412 → 4 and 310 |
| 1,024-byte string | 1.67× / 1.61× | 12 and 2,378 → 7 and 1,305 |
| Same string after eight assignments | 4.43× / 4.36× | 26 and 9,866 → 7 and 1,305 |
| Four-node recursive chain | 1.30× / 1.31× | 21 and 768 → 13 and 632 |

## Operation and controls

The source stays live across a process batch. Each operation clones a fully built message into a fresh destination and drops the destination before the next operation. Rust calls the Google-generated type's public `Clone::clone` against pbrs. C upb creates a default arena, calls `upb_Message_DeepClone` and frees the arena. C++ creates a default `google::protobuf::Arena`, creates its generated destination message in that arena, calls `CopyFrom` and destroys the arena. The C++ runtime comes from upstream v35.1 with the documented conda-forge packaging patches. [Generated schema](../../../proto/codec_cases.proto) · [C upb implementation](c-upb/peer.c) · [Full C++ implementation](cpp/copy.cc) · [C++ distribution and compiler provenance](../kernel-upb-lifecycle-20261207/cpp/README.md)

The fixtures cover an empty message, six populated scalar fields, a 1,024-byte ASCII string of `h`, the same final string after assigning 1,024 copies of each letter `a` through `h`, and a four-node chain with values 1 through 4. Source construction, mutation, serialization and teardown are outside timing. Different kernels can retain or reuse different storage while constructing the string history. The measured cost begins after that construction. Wire checks cover every shape. Mutating and dropping string and recursive sources exercises copy independence, and the Rust verifier also checks copying over an existing destination. Pinned `protoc` checks the C++ outputs and a deliberately damaged scalar fixture exercises rejection. [Rust checks](rust/main.rs) · [C checks](c-upb/README.md) · [Independent C++ wire checks](cpp/verify.py)

Each process warms the same clone loop with one eighth of the measured iteration count. All four timing executables are uninstrumented. Every block rotates the starting shape and the first arm. Arm order reverses in alternate groups of four blocks. Each arm occupies every position four times per shape in each 16-block capture. Two captures on Linux x86-64 used the same executables pinned to logical CPU 2 on an AMD EPYC 9V74 VM. Process CPU and monotonic elapsed time cover whole batches of 48,000–180,000 copies. The median wall/CPU batch ratio was 1.001 in each capture. The shared cgroup recorded 41,384 µs and 24,003 µs of throttling respectively, and the slowest wall/CPU batch ratio was 2.195. These measurements cover single-thread clone and drop. RPC throughput, tail latency, serialization, parsing and other hosts require their own measurements. [Block driver](drive.py) · [First capture](first/timings.csv) · [Repeat capture](repeat/timings.csv)

Allocation counts use separately built executables and 256/512-clone batches. Rust counts global allocation and reallocation requests, all requested bytes and explicit deallocations. C counts upstream global allocator calls. C++ counts successful global scalar and array allocation operators and corresponding deletes, including aligned and nothrow forms. A control attributed a 65,552-byte arena allocation to the pinned protobuf shared library. Direct C allocations and allocator bookkeeping fall outside the C++ counter. [All four raw counters](allocations.csv) · [Rust meter](rust/meter.rs) · [C++ counter controls](cpp/allocation/README.md)

## Replay

Use Python 3.11 or newer. Checking the recorded tables only requires its standard library. Source preparation verifies both Git commits and the binding, schema and wire inputs, writes two separate Cargo consumers in a fresh work directory, and leaves the source checkout untouched.

```sh
evidence="$PWD/docs/evidence/kernel-clone-20261207"
python3 "$evidence/summary.py" --check "$evidence/results.md"
python3 "$evidence/replay.py" --repo "$PWD" --work "$(mktemp -d)" --prepare
```

The full replay uses Rust 1.100.0, GCC/G++, GNU tar, pkg-config, patch and a Linux x86-64 host. Supply the pinned C++ sysroot or use `--cpp-packages DIR` and zstd to extract the five checksum-pinned conda-forge packages into scratch. The C upb build uses the official `protobuf 4.35.1-release` crate and its locked release build. An existing reference C archive can be supplied with `--upb-archive FILE`, and a nonstandard Cargo cache with `--upb-crate FILE`. The consumer uses its saved Cargo lockfile in both Rust builds. [C++ package names and checksums](../kernel-upb-lifecycle-20261207/cpp/packages.json) · [C++ provisioning](../kernel-upb-lifecycle-20261207/cpp/README.md#replay) · [C upb provisioning](../kernel-upb-lifecycle-20261207/README.md#replay-locally) · [Capture identities](capture.json)

```sh
work=$(mktemp -d)
python3 "$evidence/replay.py" --repo "$PWD" --work "$work" \
  --cpp-sysroot "$cpp_sysroot" --upb-crate "$protobuf_crate" --upb-archive "$upb_archive"
```

This command builds all arms, runs semantic checks and allocation counters, and writes the resolved revisions, binary digests and allocation totals in scratch. To collect both 16-block timing sets, run the command in a new work directory and add `--cpu N` for an allowed, idle logical CPU. It records the two cgroup snapshots for each capture and writes a new `results.md`. The default Rust candidate is the captured commit. `--ref REV` selects another commit from the same repository while preserving the baseline and fixtures. Absolute library paths, compiler versions and build directories can affect rebuilt executable hashes. [Replay implementation](replay.py)
