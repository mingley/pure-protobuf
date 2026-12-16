# Deep copies of distinct byte strings in the Google-generated kernel

**Cloning 1,024 distinct eight-byte values and dropping the copy took
30.51 µs of CPU, down from 36.20 µs. C upb took 6.63 µs.** The change
reached 1.19× prior Rust and 0.22× C upb. With jemalloc it reached
1.10× prior Rust and 0.36× C. These are single-host development measurements.

[114 parse and clone results](table.md) · [Longer runs](longer.md) · [jemalloc](allocator.md) · [Profile](profile/README.md) · [Replay](#replay-the-saved-results) · [Previous study](../kernel-split-values/README.md)

| Input on glibc | Prior Rust | pbrs | C upb | Prior / new | C / new | ≥1.5× C |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Clone 256 distinct | 9.24 µs | 7.81 µs | 1.75 µs | 1.19× | 0.22× | 0/48 |
| Clone 1,024 distinct | 36.20 µs | 30.51 µs | 6.63 µs | 1.19× | 0.22× | 0/48 |
| Clone 512 pairs | 36.46 µs | 30.74 µs | 6.60 µs | 1.18× | 0.21× | 0/48 |
| Clone 1,024, every eighth empty | 32.70 µs | 27.88 µs | 6.78 µs | 1.17× | 0.24× | 0/48 |
| Clone 1,024, cycle of 26 | 3.30 µs | 3.31 µs | 6.55 µs | 1.00× | 1.97× | 46/48 |
| Clone 1,024 strings, 16 distinct | 3.38 µs | 3.33 µs | 6.62 µs | 1.02× | 2.00× | 47/48 |
| Parse 1,024 distinct | 22.08 µs | 21.84 µs | 10.05 µs | 1.01× | 0.46× | 0/48 |
| Parse 1,024, every eighth empty | 20.66 µs | 20.12 µs | 10.12 µs | 1.03× | 0.51× | 0/48 |
| Parse 1,024, cycle of 26 | 5.56 µs | 5.59 µs | 10.10 µs | 1.00× | 1.82× | 44/48 |

Including **every** main, longer and additional allocator pair, 5/57
parse inputs and 10/57 clone inputs reached 1.5× C in all repeats.
The two glibc builds gave 1.20× and 1.18× against prior Rust for
distinct clones. The longer check gave 1.19×. The 32-value cyclic
control gave 1.00× for parse and 1.06× for clone.

**Remaining losses.** The three lowest longer-run ratios among cases
slower than earlier Rust in both the primary and longer comparison follow.

| Input | Prior / new CPU | Longer | Longer repeat / new |
| --- | ---: | ---: | ---: |
| Clone `empty1024` | 0.990× | 0.984× | 1.047× |
| Parse `b2-8` | 0.987× | 0.990× | 0.992× |
| Clone `draw16` | 0.988× | 0.995× | 0.996× |

## What changed

A [deep copy](../../../src/runtime/layout.rs) must still work after the
source changes or drops. The generated API exposes pointers to `Vec<u8>`
headers. The old path allocated a pinned header block for each eight
values. For a run of at least 256 slots the new path can put the headers
in one boxed slice. It clones each nonempty payload independently. The
[arena](../../../src/runtime/arena.rs) owns the slice before publishing
pointers. Growth and fusion relink pinned nodes. No public type changed.

If slot 65 points into the first 64 headers, the existing reuse path takes
priority. Short runs, null pointers, mixed kinds and groups containing
only empty values stay on the ordinary path. The [generated regression](../../../rust_out_shared/src/enum_map_regression.rs)
exercises 337 values, source edits and drop, fusion, further list growth
and subsequent mutation. See the [pointer invariants](../../unsafe-invariants.md).

Two alternatives explain the layout.

- [6cc65a7](https://github.com/mingley/pure-protobuf/commit/6cc65a7c1fe7909e24da2803658939a7a129181e)
  stored runs with single headers. Adding a clone to a parent with 256
  small children could grow its vector and retain another 1,816 requested
  bytes. Nine of [120 transfers](initial/fused/fast.heap) retained more
  requested bytes and 12 requested more cumulatively.
- [efc1988](blocks/README.md) fixed those transfers but made small block
  copies slower. Building eight headers directly in the final revision
  kept the maximum instruction increase on the 21 standard profiles per
  operation below 0.28%. Wall time can still vary.

## Allocation and teardown

| Clone and drop | Prior Rust | pbrs |
| --- | ---: | ---: |
| Requests, 1,024 distinct | 1,158 | 1,032 |
| Peak live requested and after clear | 50,507 B | 49,683 B |
| glibc usable after clear | 66,960 B | 66,160 B |
| [Instructions, distinct](profile/unique1024-base.svg) | 498,185 | [447,471](profile/unique1024-fast.svg) |
| Requests, every eighth empty | 1,030 | 904 |
| Peak live requested and after clear | 49,483 B | 48,659 B |
| [Instructions, every eighth empty](profile/split1024-base.svg) | 456,609 | [397,029](profile/split1024-fast.svg) |

[Callgrind](profile/README.md) counted eight fresh copies and drops in a
separate run. The distinct case spent 124,580 of 447,471 simulated
instructions in arena teardown. Allocation and free calls, including
callees across both construction and teardown, used 371,214. This leaves
17.0% outside the allocator. Dividing the complete operation by 1,024
gives about 437 instructions per nonempty payload, including fixed costs.
With every eighth empty, 397,029 / 896 gives 443, with 18.2% outside
allocation. Neither profile directly measures CPU time inside malloc.

[Heap records](first/clone/extras/fast.heap) give parse then clone. Each
group lists allocation and reallocation requests, cumulative requested
bytes, live requested and usable bytes, the latter two after clear and
peak live requested. Only five of the standard 122 inputs changed
requested bytes on clone, all lower. Parsing requested the same bytes.
Allocator rounding added up to 64 B on five parses. The [72 donors](ownership/fast.heap)
and [189 split packed inputs](ownership/split.txt) kept their allocation traffic.

Of [835 sparse shapes](../kernel-split-values/shapes.py) per build,
19 requested fewer bytes on clone. None increased peak or retained
requested bytes. Usable memory grew by up to 80 B on 17 parses. The 35
additional donor cases were unchanged. On the [120 transfers](fused.rs)
into parents with 0–256 prefixes and 1–32 clones, 60 retained less and
60 were unchanged. The test checks serialization after source drop.
RSS and allocator retention outside the arena remain unmeasured.

On this x86-64 build [both](profile/base.stack) [versions](profile/fast.stack)
of `clone_byte_items` push six registers and adjust the stack by 264 B.
The separate run helper pushes three and adjusts by 64 B. The existing
4 KiB reuse table takes a different path. Whole-task stack peaks, other
architectures, independent hosts and full feature parity remain open.

## Measurement

On December 16, 2026, two clean builds compared
[384891a](https://github.com/mingley/pure-protobuf/commit/384891a82e2ce8b4875ab9c2526795db443a93a2)
and [b50394a](https://github.com/mingley/pure-protobuf/commit/b50394a2f998e41eaad47afa50c161a413817423)
against direct C upb 35.1 on CPUs 2 and 1 of one Linux x86-64 AMD EPYC
9V74. The [Rust](../kernel-byte-payloads/copy.rs) and [C](../kernel-byte-payloads/copy.c)
clone drivers start with a parsed source and include dropping each copy.
Parse constructs, parses and drops a fresh message. The drivers verify
wire output separately and check malformed controls. The [additional
inputs](../kernel-byte-payloads/controls.py) include random draws, distinct
values, splits, collisions and UTF-8. No quota throttling occurred during
the timing groups.

Each input runs all 24 orders of the earlier executable, its identical
repeat, the new executable and C upb on each build. Each process warms
up for 16 batches and times 256. [Raw rows](first/clone/bytes/timing.jsonl)
give operations per batch `n` and total CPU ns, batch wall p50 and
batch wall p99. Divide CPU by `256 × n`. Ratios are medians of paired
ratios. The separate longer check on build two uses four times the
batch size for cases under 0.99× prior Rust on either build plus
small and all-distinct controls. It contributes to target counts only.

[An extra run](allocator.sh) repeats the 13 additional deep-copy inputs
on the same binaries under jemalloc 5.3.0 instead of glibc 2.41.
It checks the malloc and free bindings of both Rust builds and the C
peer. The 48 additional pairs per input count toward the strict targets.
The standard table uses glibc alone. Each workload is local to this host.

## Replay the saved results

Run from the repository root with Python 3.11 or newer.

```bash
d=docs/evidence/kernel-byte-payloads
p=docs/evidence/kernel-distinct-payloads
python3 -B "$d/verify.py" "$p"
python3 -B "$d/check_ownership.py" "$p/ownership"
python3 -B "$p/memory.py" "$p"
python3 -B "$p/memory.py" "$p/initial" initial
python3 -B "$p/costs.py" | diff -u "$p/profile/README.md" -
python3 -B "$p/allocator.py" "$p" | diff -u "$p/allocator.md" -
python3 -B "$d/table.py" "$p" | diff -u "$p/table.md" -
python3 -B "$d/longer.py" "$p" | diff -u "$p/longer.md" -
python3 -B docs/benchmarks/test_targets.py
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
p=docs/evidence/kernel-distinct-payloads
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
bash "$p/profile.sh" "$out/first/clone"
python3 -B "$p/costs.py" --capture "$out/first/clone" "$out/profile"

for phase in first repeat; do
    cpu=2
    if [[ $phase == repeat ]]; then cpu=1; fi
    for op in parse clone; do
        bash "$d/times.sh" "$out/$phase/$op" "$cpu"
    done
done
python3 -B "$d/table.py" "$out"
taskset -c 2 python3 -B "$d/longer.py" "$out" measure
bash "$p/allocator.sh" "$out"
python3 -B "$p/allocator.py" "$out"
```

To reproduce the initial transfer regression, keep the same environment.

```bash
trial=$(mktemp -d)
mkdir "$trial/first"
bash "$p/initial/replay.sh" "$trial/first/parse" parse
bash "$p/initial/fused.sh" "$trial"
python3 -B "$p/memory.py" "$trial" initial
```

## Compatibility

[Native conformance](native.json) passed 5,631 binary/JSON and 909 text
cases per pass through Edition 2023. The [Google Rust testee](rust-out.json)
still skips 2,796 binary/JSON and 909 text cases. It fails the same
[recommended extension check](../kernel-google-conformance-20261207/README.md#why-the-generated-rust-testee-misses-field-133).
This prevents a full conformance claim. The 19 upstream suites and one
local suite passed 248 integration tests plus eleven unit tests with
seven documented exclusions. Strict-provenance Miri passed 17 focused
tests, the generated independent-clone regression, and the
[clone and fusion probe](../kernel-byte-payloads/empty.rs).

Use the [local compatibility checks](../../gap-audit.md#local-compatibility-checks-on-december-16)
at `b50394a` and the `out` directory from the build above.

```bash
cargo test --locked -p pbrs --lib --test upb_kernel --test fuzz_parse --test repeated_storage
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
