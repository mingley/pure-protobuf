# Fresh output for reflected messages with scalar children

**PK-18i · local dev-loop evidence · December 13, 2026.** Use
`DynamicMessage::serialize()` for a fresh vector. For a length-delimited
child holding one known scalar, pbrs can now write the outer header, inner
header and value into that vector in one pass. No binding regeneration
or schema change is needed. If you can reuse a buffer, see the
[`encode` example](../reflection-preflight/README.md).

For a 16,384-byte child the change took **57–59% less CPU time** than
the previous writer. The peer took about **2.06×** as much CPU as the
new writer. The 3× target remains open. These are reflected writes,
separate from generated bindings, the Google kernel and gRPC.

## Where did the time go?

The [input](../reflection-packed-20261213/cases.proto) is a parent with
a single child containing a 16,381-byte string. Its own tag and length
take three bytes. The parent adds four more, for 16,388 bytes on the wire.
All rows start with a parsed message and return a new owned vector.

| Fresh writer | Allocation requests | Requested bytes | Payload slice bytes | CPU ns, debug 1 | CPU ns, debug 0 |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Previous](current.json) | 4 | 32,788 | 32,770 | 675.8 | 678.9 |
| [Direct with ordinary vector growth](growth.json) | 2 | 16,396 | 16,386 | 320.1 | 315.9 |
| [Direct with reservation](direct.json) | 1 | 16,388 | 16,386 | 287.7 | 289.3 |
| [prost-reflect 0.16.5](peer.json) | 1 | 16,388 | Unmeasured | 588.1 | 598.5 |

1. The [previous writer](current.svg) grew both the child and the parent
   vectors. It copied the child into the parent after writing the payload.
   Writing directly removed two allocation requests and a full
   16,384-byte emission.
2. The [control](growth.patch) omits just the advance reservation. It
   opens an eight-byte vector for the header and then grows it. Reserving
   the complete field removed that extra request. [The final profile](direct.svg)
   used 50.05% fewer instructions than the original.
3. The [runtime counters](emissions.rs) count slice writes, including
   multi-byte prefixes. They exclude individual byte writes and allocator
   moves. The [original](current.csv), [control](growth.csv) and
   [final](direct.csv) measurements run separately from the clocks.

## What improved and what still loses?

These are medians of paired timing ratios across 12 rounds per build
on one AMD EPYC 9V74. A ratio above one favors the new writer. Ranges
cover the two release builds, with debug information levels 1 and 0.

| Fresh write, 16,384-byte child | CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: |
| Previous / new | 2.35–2.42 | 2.35–2.42 | 2.27 | 2.19–2.23 |
| Peer / new | 2.05–2.06 | 2.05–2.06 | 2.00 | 2.04–2.08 |

The 16,383-byte child also changed from a CPU loss to a win at
2.03–2.07× the peer's speed. Both cases still fall short of 3×.
A child with 256 packed words took three requests totaling 2,065 bytes
and reached only 2.10–2.18× on CPU. **PK-18j** should measure reuse of
the packed payload length while preserving mixed-value checks.

- Of 52 inputs, 31 fresh writes, 41 reused writes and 19 length
  calculations reached 3× the peer on all four measures in each of six
  blocks. Before the change the counts in this run were 25, 38 and 21.
  The 127-, 128- and 129-byte children crossed the fresh threshold.
  Two mixed fresh writes and two depth-only length cases dropped below it.
  The report lists every crossing. Movements outside the eligible path
  are sensitive to timing and code layout.
- No request count or requested byte total grew. The largest instruction
  increase was 0.65% for a fresh two-level chain. Empty fresh writes used
  0.6–0.9 ns more CPU. Scalar reuse lost CPU in one build and gained in
  the other. See the [debug 1](samples-1.json.gz) and [debug 0](samples-0.json.gz)
  data for all losses.
- [GNU binutils](frames.json) reported 7,052 extra text bytes in each
  consumer. The maximum stack pointer offset for unwinding `serialize`
  went from 48 to 528 bytes. The previous function called a separate
  `write_with` with a 496-byte offset. The new function includes more
  of the writer. These offsets do not measure peak stack. The shortcut
  runs only at the root and adds no recursive sizing.

## Scope and correctness

Each eligible singular child of the root can use the shortcut. Maps,
groups, repeated values, children with unknown fields, MessageSets and
deeper subtrees keep the general writer. An implicit default leaves
a present empty child. An explicit default remains on the wire. See
[the split-output and presence tests](../../../tests/dynamic.rs).

The [companion schema](wrappers.proto) puts a bytes child and a string
child next to an implicit zero. The [C++ and Python checks](wrappers.py)
and [Rust consumer](wrappers.rs) compare upb, pure Python, pbrs and
prost-reflect with C++ `protoc` at 127/128 and 16,383/16,384 bytes,
plus an explicit empty field. Revisit the change on any wire mismatch,
lost presence or [conformance](conformance.json) regression.

## Check the saved results

From the repository root, run these commands with Python 3.12 and GNU
sed. The CSV contains individual timings and paired ratios for all 156
operations per implementation and build.

```sh
study=docs/evidence/reflection-fresh
bash "$study/study.sh"
bash "$study/study.sh" --csv > /tmp/reflection-fresh.csv
python3 -B "$study/check.py"
```

## Repeat the experiment

Use the [PK-18h tools, clocks and cost batches](../reflection-preflight/README.md#check-the-results)
with Linux x86-64, Rust 1.100.0, Valgrind 3.24.0, GNU binutils, `protoc`
35.1, Python protobuf 7.35.1 and the cached locked dependencies. Pick
one available CPU. `815e0a3` has the same consumer source as `1f823a7`.
The peer runs from the baseline executable in each build.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-fresh"
base="$study/../reflection-child"
prev="$study/../reflection-preflight"
before=815e0a317477c5ae3f160d2ff9fa4ff3af770e87
after=938a01759a440b3564675f58aca7a6125f4cb08c
out="$(mktemp -d)/measure"
export CARGO_NET_OFFLINE=true
bash "$base/prepare.sh" "$out"
cd "$out"
bash "$study/study.sh" --prepare
for build in "$base/build.sh" "$prev/release.sh" "$study/emissions.sh"; do
    bash "$build" current "$before"
    bash "$build" growth "$after" "$study/growth.patch"
    bash "$build" direct "$after"
done
python3 -B profile.py peer
bash "$study/flames.sh" current direct
bash "$study/wrappers.sh"
python3 -B "$study/check.py" "$out"
python3 -B frames.py
# Inspect the old separate call and the unwind records if needed.
objdump -Cd current.1 > current.asm
readelf -W --debug-dump=frames-interp current.1 > current.frames
taskset -c 2 python3 -B timing.py 1
taskset -c 2 python3 -B timing.py 0
python3 -B report.py "$out"
```
