# Deep copies when repeated labels change

[All 114 results](table.md) · [Allocation counts](spread.md) · [Longer controls](longer.md) · [jemalloc](allocator.md) · [Target coverage](../../benchmarks/README.md#target-coverage)

**On 1,024 eight-byte draws from 32 labels, parsing took 4.99 µs and
cloning took 4.05 µs.** Both medians beat C upb. Neither cleared the
1.5× target on every pair. With all labels distinct C still leads.

| Operation | Earlier Rust | New Rust | C upb 35.1 | Earlier / new | C / new | ≥1.5× C |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Parse and drop | 21.28 µs | 4.99 µs | 10.01 µs | 4.27× | 2.01× | 47/48 |
| Deep copy and drop | 34.83 µs | 4.05 µs | 6.50 µs | 8.63× | 1.60× | 43/48 |
| Deep copy under jemalloc | 20.22 µs | 2.96 µs | 6.71 µs | 6.87× | 2.28× | 47/48 |

These are medians of process CPU per operation and of paired ratios.
The first two rows use glibc. Across all recorded controls on this host,
**7/57 parse cases and 11/57 clone cases** cleared 1.5× in every pair.

## Why the first miss mattered

The [original parser](analysis/README.md) sampled 64 fields. They covered
30 of the 32 labels. At slot 95 an unfamiliar label collided with a known
one. The parser gave up at the beginning of that eight-slot block. The
clone lost its first pointer match at slot 88. It copied nearly every
remaining payload independently.

[Parsing](../../../src/runtime/decode.rs) now keeps up to eight additional
exact matches. The first new label triggers a check of 128 fields from
its block boundary. In the first block after the sample, the first slot must match and
the check spans the remaining complete fields. That first alias changes
the strategy used by a later clone. New labels still require the right
tag, length and any required UTF-8 checks. Short comparisons cover all
bytes, including the interior of a label.

[Cloning](../../../src/runtime/layout.rs) checks up to four blocks before
making individual copies. It uses exact header addresses to look up
destination slots, even after a bucket collision. New buffers belong to
the destination. Nulls, mixed types or too many new headers resume
ordinary copying. See [ownership and fallback](../../unsafe-invariants.md#string-header-stability).

| Draw32 | Prior requests | New requests | Prior requested bytes | New requested bytes | Prior instructions | New instructions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [Parse](first/parse/extras/fast.jsonl) | 1,138 | 90 | 65,971 | 35,179 | 405,799 | 81,989 |
| [Clone](first/clone/extras/fast.jsonl) | 1,131 | 83 | 49,715 | 18,923 | 492,629 | 65,424 |

These are allocator requests and simulated Callgrind instructions.
[Earlier parse](first/parse/extras/base.jsonl) · [Earlier clone](first/clone/extras/base.jsonl)

## Controls and remaining losses

* [669 generated inputs](spread.jsonl) include 64 seeds per alphabet,
  changes at the sample boundary, switches to adjacent pairs, tag and
  width controls, collisions and varying header layouts. Requests fell
  on 220 parses and 231 clones. The draw32 request reduction transferred to
  51 of 64 seeds. Thirteen tied. No measured heap field grew.
* [A second generation](copies.jsonl) improved on 235 of the same inputs.
  Both generations improved on 32 of [94 additional offsets](reclone.txt).
  No second copy needed more requests than the first in the new build.
  Every clone was checked against the wire. The C peer checks the
  669 input wires separately.
* [An earlier attempt](https://github.com/mingley/pure-protobuf/commit/a9def6f0ace6dd505f6214ba02eb15c58739b8e4)
  used up to 12 more allocator requests on eight sparse layouts. Static
  empty headers can repeat even when the nonempty payloads are distinct.
  The final check excludes them. [Both builds](memory.py) matched prior
  request counts across 835 sparse layouts. The second build matched
  35 donor controls. All 189 separate split controls matched too.
  Of 160 [fused copy cases](fused/fast.heap), 24 improved and
  136 tied on requests.
* All-distinct 1,024-value inputs still take 21.70 µs to parse and
  29.85 µs to clone, or 0.46× and 0.22× C. For 512 adjacent pairs, the
  clone was 0.34× C. The [longer run](longer.md) found 0.82× **prior Rust**
  on a 1,024-empty clone and 0.86× on the duplicate empty control.
  Both remain above 6× C. Investigate the slowdown before extending
  this approach to more fields. All-empty clones bypass the new lookup.
* [Parse](first/parse/fast.stack) and [clone](first/clone/fast.stack)
  prologues show 168 and 472 bytes subtracted from the stack pointer
  for the new nonrecursive helpers. The existing clone lookup still
  reserves over 4 KiB. These are individual frames, excluding pushes
  and callees. Whole-task peak stack and independent-host performance
  remain open.

## Measurement

On December 16, 2026, two clean builds compared
[3e860a7](https://github.com/mingley/pure-protobuf/commit/3e860a7296937750d72f52c1d247d3cf78fe3ed6)
and [1f71a0b](https://github.com/mingley/pure-protobuf/commit/1f71a0b0bd1b78bce88a3d95440d356f4773f53a)
against direct C upb 35.1 on CPUs 2 and 1 of one Linux x86-64 AMD EPYC
9V74. The [Rust](../kernel-byte-payloads/copy.rs) and [C](../kernel-byte-payloads/copy.c)
clone drivers start with a parsed source and include dropping each copy.
Parse constructs, parses and drops a fresh message. The drivers verify
wire output separately and check malformed controls. The [additional
inputs](../kernel-byte-payloads/controls.py) include random draws, distinct
values, splits, collisions and UTF-8. No quota throttling occurred during
the timing groups. Separate server compilation and local checks shared
the machine on other logical CPUs. The host was not isolated.

Each input runs all 24 orders of the earlier executable, its identical
repeat, the new executable and C upb on each build. Each process warms
up for 16 batches and times 256. [Raw rows](first/clone/extras/timing.jsonl)
give operations per batch `n` and total CPU ns, batch wall p50 and
batch wall p99. Divide CPU by `256 × n`. Ratios are medians of paired
ratios. The separate longer check on build two uses four times the
batch size for cases under 0.99× prior Rust on either build plus
small and all-distinct controls. It contributes to target counts only.

[An extra run](../kernel-distinct-payloads/allocator.sh) repeats the 13 additional deep-copy inputs
on the same binaries under jemalloc 5.3.0 instead of glibc 2.41.
It checks the malloc and free bindings of both Rust builds and the C
peer. The 48 additional pairs per input count toward the strict targets.
The standard table uses glibc alone. Each workload is local to this host.

## Replay the saved results

Run from the repository root with Python 3.11 or later.

```bash
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-dictionary-clones
python3 -B "$p/analysis/trace.py" | diff -u "$p/analysis/trace.md" -
python3 -B "$p/spread.py" "$p/spread.jsonl" | diff -u "$p/spread.md" -
python3 -B "$p/check.py"
python3 -B "$d/verify.py" "$p"
python3 -B "$d/check_ownership.py" "$p/ownership"
python3 -B "$p/memory.py" "$p"
python3 -B "$d/table.py" "$p" | diff -u "$p/table.md" -
python3 -B "$d/longer.py" "$p" | diff -u "$p/longer.md" -
python3 -B docs/evidence/kernel-distinct-payloads/allocator.py "$p" | diff -u "$p/allocator.md" -
```

## Rebuild the comparison

Use Linux x86-64, glibc, cgroup v2, Rust 1.100.0 with the locked crates
cached, protoc 35.1, GCC 14.2, Valgrind 3.24 and CPUs 1 and 2.
Use jemalloc 5.3.0 for the additional control. Set `JEMALLOC` to the
absolute library path if it differs from the Debian x86-64 default.
Set `UPB_INCLUDE` and `UPB_LIBRARY` per the [C upb setup](../kernel-packed/README.md#replay).
The SHA-256 of `liblibupb.a` was
`4516741503130d19af8dbea7d2787943b2a5f400eac699f25d59962617164b08`.
The [build wrapper](replay.sh) uses the previous study's drivers and
pins both Rust revisions. Use a checkout containing both commits.
Keep other builds and benchmarks off the host during timing.

```bash
set -euo pipefail
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_INCREMENTAL=0
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-dictionary-clones
prev=docs/evidence/kernel-distinct-payloads
out=$(mktemp -d)
for phase in first repeat; do
    mkdir "$out/$phase"
    for op in parse clone; do
        taskset -c 2 bash "$p/replay.sh" "$out/$phase/$op" "$op"
    done
    taskset -c 2 bash "$d/generated.sh" "$out/$phase/parse"
done
python3 -B "$d/verify.py" "$out"
taskset -c 2 bash "$p/replay.sh" "$out" ownership
python3 -B "$d/check_ownership.py" "$out/ownership"
bash "$p/fused.sh" "$out"
python3 -B "$p/memory.py" "$out" capture
for op in parse clone; do bash "$p/profile.sh" "$out/first/$op"; done
python3 -B "$p/spread.py" --capture "$out/first/parse/extras" > "$out/spread.jsonl"
python3 -B "$p/spread.py" "$out/spread.jsonl"
for rev in 3e860a7 1f71a0b; do
    bash docs/evidence/kernel-payload-lifetime/reclone.sh "$out/$rev" "$rev" > "$out/$rev.txt"
done
python3 -B "$p/check.py" --capture "$out/3e860a7" "$out/1f71a0b" > "$out/copies.jsonl"

for phase in first repeat; do
    cpu=2
    if [[ $phase == repeat ]]; then cpu=1; fi
    for op in parse clone; do
        bash "$d/times.sh" "$out/$phase/$op" "$cpu"
    done
done
python3 -B "$d/table.py" "$out"
taskset -c 2 python3 -B "$d/longer.py" "$out" measure
bash "$prev/allocator.sh" "$out"
python3 -B "$prev/allocator.py" "$out"
```

## Compatibility

[Native conformance](native.json) passed 5,631 binary/JSON and 909 text
cases per pass through Edition 2023. The [Google Rust testee](rust-out.json)
still skips 2,796 binary/JSON and 909 text cases. It fails the same
[recommended extension check](../kernel-google-conformance-20261207/README.md#why-the-generated-rust-testee-misses-field-133).
This prevents a full conformance claim. The 19 upstream suites and one
local suite passed 248 integration tests plus eleven unit tests with
seven documented exclusions. Strict-provenance Miri passed 20 focused
tests, the generated independent-clone regression, and the
[clone and fusion probe](../kernel-byte-payloads/empty.rs).

Use the [local compatibility checks](../../gap-audit.md#local-compatibility-checks-on-december-16)
at `1f71a0b` and the `out` directory from the build above.

```bash
cargo test --offline --locked -p pbrs --lib --test upb_kernel --test fuzz_parse --test repeated_storage
cargo +1.85.0 check --offline --locked -p pbrs --no-default-features --features std
cargo check --offline --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
./scripts/test-rust-out-shared.sh
./scripts/conformance.sh
# This returns a failure for the known extension case.
./scripts/conformance.sh --testee rust-out
```

```bash
export RUSTUP_TOOLCHAIN=nightly-2026-12-06 MIRIFLAGS=-Zmiri-strict-provenance
cargo miri test --locked -p pbrs --no-default-features --features std --lib --test upb_kernel -- \
    runtime::layout::tests runtime::arena::tests repeated_strings_validate decoded_strings_keep \
    long_repeated_labels repeated_label_collision repeated_lengths_cross
cargo miri test --locked --manifest-path rust_out_shared/Cargo.toml --lib -- \
    distinct_and_paired_byte_buffers_belong_to_the_clone
cargo miri run --locked --manifest-path "$out/first/parse/empty/Cargo.toml"
```
