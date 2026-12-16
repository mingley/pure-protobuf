# How much does owning each parsed array cost?

**[44 fresh-parse comparisons](table.md)** · [Before](https://github.com/mingley/pure-protobuf/tree/61b9ac333a13dc20ee761594c3d9d0b238ead1ab) · [After](https://github.com/mingley/pure-protobuf/tree/df454c0a5adb15328f398a0fed91089b635ace1e) · [Target coverage](../../benchmarks/README.md#target-coverage)

Parsing 1,024 eight-byte values took **26.5 µs**, down from 61.6 µs.
Direct C upb still took only 10.3 µs. With 1,024 **empty** values,
Rust took **748 ns** versus 10,148 ns for C. The empty case and the
256-boolean case reached 1.5× C in all 48 pairs. The other 42 missed
at least once.

## What changed

[UK-07w](../../../src/runtime/arena.rs) keeps each repeated array in
a pinned arena node, eliminating a separate vector of owners. A merge
moves ownership and updates the weak owner while keeping addresses
stable. Teardown is iterative. [Repeated strings and bytes](../../../src/runtime/decode.rs)
share one node per eight complete nonempty headers. The payloads
remain separate. A short run uses single headers. Runs of empty values
grow the output once. The decoder still validates each nonempty field,
keeps complete prefixes on malformed input and respects oneof presence.

After the initial change, small scalar controls were slower. The final
decoder reads presence only for required or nested fields during
initialization checks. It also uses the field it already resolved
when storing singular strings and bytes. The [ownership rules in section 2.3](../../unsafe-invariants.md)
cover fusion, replacement and pointer stability.

| Input | Allocation requests before → after | Requested bytes | Callgrind instructions |
| --- | ---: | ---: | ---: |
| Mixed, 256 per fixed field | 25 → 23 | 29,846 → 29,806 | 20,436 → 18,940 |
| 1,024 × 8 bytes | 2,072 → 1,165 | 82,187 → 66,763 | 896,869 → 439,625 |
| 1,024 empty byte strings | 15 → 6 | 33,067 → 16,715 | 86,961 → 9,635 |

[Mixed before](run/ordinary/base.svg) · [Mixed after](run/ordinary/fast.svg) · [Bytes before](run/bytes/base.svg) · [Bytes after](run/bytes/fast.svg)

Both builds passed the 45 instruction checks. The [heap checks](verify.py)
found no increases in requests or requested bytes across 109 canonical
cases, 189 split runs and 54 donor cases. glibc usable bytes increased
on six donor cases, by at most 0.67%. The largest relative increase was
34,832 → 35,064 bytes for 64 fused children with three eight-byte values each.
We discarded a version that linked each small header separately because
it increased usable bytes on cloning 1,024 empty values by 16%.

## Limits and controls

This is one Linux x86-64 host, an AMD EPYC 9V74. Each row uses process
CPU for parse and drop on the same data, including an unchanged Rust
repeat. The [first build](run/pins.sha256) ran on CPU 2, the
[clean rebuild](repeat/pins.sha256) on CPU 1. Each used all 24 orders
of earlier Rust, its repeat, the candidate and direct C upb 35.1.
The two builds used the same runtime source and independent build
directories. No cgroup throttling was recorded during timing.

The [full table](table.md) reports medians of CPU samples and paired
ratios separately. It excludes longer diagnostic batches. Those reran
small controls and any case below 0.99× earlier Rust in either full run.
On the empty message in the bytes schema, the full comparison measured
0.985× against earlier Rust. At four times the batch size, the result was
0.982× against that baseline and 0.996× against its unchanged repeat.
The single 128-byte field was essentially even at 0.999× in the longer
check. These costs remain visible. The experiment covers neither network
traffic nor full protobuf conformance.

## Replay the saved results

From the repository root with Python 3.11 or later, run the following.

```bash
d=docs/evidence/kernel-array-owner
for group in run repeat; do python3 -B "$d/verify.py" "$d/$group"; done
python3 -B "$d/table.py" | cmp - "$d/table.md"
for schema in ordinary bytes; do python3 -B "$d/controls.py" "$schema"; done
```

## Rebuild the comparison

Use Rust 1.100.0, cached locked dependencies, protoc 35.1, GCC 14.2,
Valgrind, taskset and [the same upb build](../kernel-packed-decode/README.md#reproduce).
Set `UPB_INCLUDE` to the libupb header root and `UPB_LIBRARY` to
`liblibupb.a`. Our archive had SHA-256
`4516741503130d19af8dbea7d2787943b2a5f400eac699f25d59962617164b08`.
Choose two quiet permitted CPU IDs. Keep compilation outside timing.

```bash
set -euo pipefail
d=docs/evidence/kernel-array-owner
out=$(mktemp -d)
for group in run repeat; do
    cpu=2
    if [[ $group == repeat ]]; then cpu=1; fi
    taskset -c "$cpu" bash "$d/replay.sh" "$out/$group"
    python3 -B "$d/verify.py" "$out/$group"
    CPU="$cpu" bash "$d/replay.sh" "$out/$group" times
done
python3 -B "$d/table.py" "$out"
mkdir -p "$out/controls/"{ordinary,bytes}
for schema in ordinary bytes; do
    input="$out/repeat"
    if [[ $schema == bytes ]]; then input="$input/bytes"; fi
    taskset -c 2 python3 -B "$d/controls.py" "$schema" "$out" "$input" > "$out/controls/$schema/timing.jsonl"
    python3 -B "$d/controls.py" "$schema" "$out"
done
bash "$d/generated.sh" "$out/run"
```

The [generated probe](empty.rs) fuses child messages, edits adjacent
blocks, clones, clears and reparses. To check the pointer paths with
Miri, use a nightly toolchain with Miri and rust-src. We used nightly
2026-12-16 with strict provenance.

```bash
export MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-strict-provenance"
cargo +nightly miri test --offline --locked -p pbrs --lib --test upb_kernel \
    --no-default-features --features std -- runtime::arena::tests repeated_strings_validate decoded_strings_keep
cargo +nightly miri run --manifest-path "$out/run/empty/Cargo.toml" --locked --offline
```

## Compatibility on `df454c0`

The [native conformance run](native.json) passed 5,631 binary/JSON and
909 text cases in each of three passes through Edition 2023. The
[Google-generated runner](rust-out.json) returned status 1. As at the
[previous pin](../kernel-packed-writes/varints/rust-out.json), it skipped
2,796 binary/JSON cases and all 909 text cases. It still accepted the
invalid UTF-8 string extension in the recommended suite. The Google
shared test entry point passed its 248 integration tests and eight unit
tests including replacement after arena fusion, with seven documented
exclusions. No broader conformance claim follows.

```bash
./scripts/test-rust-out-shared.sh
cargo test --offline --locked -p pbrs --lib --test upb_kernel --test fuzz_parse
./scripts/conformance.sh
./scripts/conformance.sh --testee rust-out
```
