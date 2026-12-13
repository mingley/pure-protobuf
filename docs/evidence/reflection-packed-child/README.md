# Serializing a child with one packed field

**PK-18j · local dev-loop measurements · December 13, 2026.** A fresh
`DynamicMessage::serialize()` of a child containing 256 `fixed32` values
used **9–11% less CPU** after [the change at `1d73b97`](https://github.com/mingley/pure-protobuf/commit/1d73b974ecde1148bf1405a9c0e146001198bc26).
`prost-reflect` took 2.344–2.375× as much CPU. This case still misses 3×.
These measurements cover Rust reflection only.

**For callers.** Existing descriptors and messages work unchanged.
The shortcut applies to an immediate singular child holding one packed
field. Other children can still allocate. If you have a reusable output
buffer, [`encode`](../reflection-preflight/README.md) made zero allocation
requests on this input. See [which values to push](../../guides/codegen.md#which-value-should-i-push)
and [the scalar wrapper results](../reflection-fresh/README.md).

## Why write the outer header first?

A 1,024-byte packed payload needs three bytes for its tag and length.
The resulting 1,027-byte child also needs three bytes for its tag and
length. We expected that reusing the validated payload size for both
prefixes would remove the child's temporary buffer and copy.

| Fresh writer | Requests | Requested bytes | Instructions per write | CPU ns, debug 1 | CPU ns, debug 0 |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Before](current.json) | 3 | 2,065 | 4,612 | 296.4 | 293.1 |
| [Header first](growth.json) | 2 | 1,038 | 4,309 | 265.9 | 265.1 |
| [Reserve both together](direct.json) | 1 | 1,030 | 3,462 | 229.4 | 227.3 |
| [prost-reflect 0.16.5](peer.json) | 1 | 1,030 | 9,997 | 623.4 | 631.0 |

- [Before](current.svg), `write_scalars` and its callees used 91% of
  instructions, including work to allocate and copy the child.
  [Header first](growth.svg) writes the outer prefix into a vector with
  capacity eight and reserves room for the complete field. It uses
  **6.57% fewer instructions**. The [slice counters](growth.csv) show
  34 writes totaling 1,028 bytes, down from [35 and 2,055](current.csv).
  The [meter](../reflection-fresh/emissions.rs) excludes individual bytes
  and any moves inside the allocator.
- [Reserving both together](direct.patch) removed the remaining
  [`realloc` call](direct.svg). It was fastest on this input. Two later
  cases breached the [1% instruction limit](../../plan/world-class/README.md)
  in the original fixture order, so we kept the header-first version.
  Neither version increased allocation requests or requested bytes on
  any of the 156 operations.

## Where did the one-request version lose?

The two losing inputs each have five fields, including packed words
and doubles. Neither has a child. The table splits instructions per
fresh write by the [`realloc` call chain](realloc.json) in Callgrind.
All three writers requested the same four allocations totaling 684 bytes
for 15 elements and 727 bytes for 16.

| Input | Before, total / in `realloc` | Header first | Reserve both | Reserve both vs before |
| --- | ---: | ---: | ---: | ---: |
| 15, original order | 3,360 / 1,120 | 3,372 / 1,120 | 3,679 / 1,431 | +9.49% |
| 16, original order | 3,255 / 1,142 | 3,267 / 1,142 | 3,534 / 1,416 | +8.57% |
| 15, child last | 3,365 / 1,125 | 3,377 / 1,125 | 3,373 / 1,125 | +0.24% |
| 16, child last | 3,346 / 1,233 | 3,358 / 1,233 | 3,354 / 1,233 | +0.24% |

The [order control](order.sh) swaps the 256-word child with the final
two-word, two-double control. It runs the same binaries, maps results
back to the original inputs and checks sizes and allocations. The extra
allocator work disappeared. Earlier allocations can affect the cost of
a later write. This experiment does not isolate a particular allocator
mechanism. The selected writer passed both orders. Its largest increase
was 0.84% for a 127-byte scalar child.

**Next, PK-18k.** Measure how the vector grows across those five fields.
The peer makes one request for exactly 206 or 219 bytes. Check individual
processes as well as both orders before revisiting the one-request child.
Keep the [validated packed loop](../../../src/dynamic.rs) and avoid
[repeated size walks](../reflection-child/README.md#why-keep-the-buffer).

## Timings, losses and limits

One Linux x86-64 AMD EPYC 9V74 host, logical CPU 2, Rust 1.100.0,
Prost 0.14.4. Each side starts with the same parsed values and returns
an owned vector for fresh writes. The [original order](../reflection-child/fixtures.py)
applies to all timings. The table gives the median paired time ratios
from 12 rounds per release build. Above one favors the selected writer.
The two builds use debug information levels 1 and 0.

| 256-word child, fresh | CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: |
| Before / selected | 1.10–1.12 | 1.10–1.12 | 1.075 | 1.07–1.10 |
| Peer / selected | 2.344–2.375 | 2.34–2.37 | 2.22–2.27 | 2.25–2.36 |

- The 16,384-byte scalar child retained one request and 2.06–2.09×
  peer speed on CPU. Its CPU time improved by about 0.5% in one build
  and increased about 2.6% in the other.
- Across 52 inputs, **36 fresh**, **38 reused** and **19 length** cases
  reached 3× on all four measures in all six blocks. The baseline counts
  here were 30, 41 and 21. The six fresh crossings involved inputs outside
  this shortcut. Short, 15-word and 15-double reuse and depth-4 and
  depth-8 size calculations dropped below 3×. Use the [raw samples](samples-1.json.gz)
  and [second build](samples-0.json.gz) to inspect variation.
- Four-level reuse took about 6% more CPU in both builds. Empty sizing
  cost 0.3–0.4 ns more. Instruction counts were unchanged on both.
  [Disassembly](code.json) of `encode` for `Vec<u8>` and `compute_size`
  matched after [removing addresses](code.py). This leaves code placement
  and callees untested as explanations. Depth-64 sizing moved in opposite
  directions across builds.
- The [consumer](frames.json) grew by 3,640 text bytes in each build.
  The maximum stack pointer offset in `serialize`'s unwind record stayed
  at 528 bytes. This does not measure peak stack use.

## Correctness

The packed sizing loop checks each dynamic value and selects the matching
writer. A mismatched element contributes zero bytes. If the entire field
disappears, the parent still emits a present empty child. Groups,
MessageSets, unknowns, maps and deeper trees keep the general path.
[Tests](../../../tests/dynamic.rs) cover mismatched values, exact NaN and
negative zero bits, unknowns, siblings and every split of a fixed buffer.

The [companion schema](packed.proto) exercises all 14 packable types,
multi-byte tags and both the inner and outer 127/128 and 16,383/16,384
length transitions. [Google upb and pure Python](packed.py) and
[both Rust consumers](packed.rs) reproduced the C++ `protoc` bytes.
Revisit the change on a wire, presence, size or [Google conformance](conformance.json)
regression, any allocation increase or a failure of the instruction gate.

## Check the saved results

From the repository root with Bash, Python 3.12 and GNU sed, use the
first two commands to verify the archived batches and timing blocks.
The CSV reports all 156 operations, four sides and two builds. It
includes every loss, and leaves instruction and allocation columns
blank for the second build because we measured those once.

```sh
study=docs/evidence/reflection-packed-child
python3 -B "$study/check.py"
bash "$study/study.sh"
bash "$study/study.sh" --csv > /tmp/reflection-packed-child.csv
```

## Repeat the experiment

Use the [existing cost batches and clocks](../reflection-preflight/README.md#check-the-results).
You need Linux x86-64, Rust 1.100.0, cached locked Cargo dependencies,
Valgrind 3.24.0, GNU binutils, `protoc` 35.1 and Python protobuf 7.35.1.
`01f973a` and `938a017` have identical runtime and consumer inputs.
`current` runs the baseline, `growth` runs the selected writer and
`direct` applies the rejected reservation to the selected source.
The peer runs in the baseline executable of each build. Adjust the
CPU number to one available on your machine.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-packed-child"
base="$study/../reflection-child"
prev="$study/../reflection-preflight"
fresh="$study/../reflection-fresh"
before=01f973abd777236148652c9799a543e47ce662f9
after=1d73b974ecde1148bf1405a9c0e146001198bc26
out="$(mktemp -d)/measure"
export CARGO_NET_OFFLINE=true
bash "$base/prepare.sh" "$out"
cd "$out"
bash "$study/study.sh" --prepare
for build in "$base/build.sh" "$prev/release.sh" "$fresh/emissions.sh"; do
    bash "$build" current "$before"
    bash "$build" direct "$after" "$study/direct.patch"
    bash "$build" growth "$after"
done
python3 -B profile.py peer
bash "$study/flames.sh" current growth direct
bash "$study/order.sh" current growth direct
python3 -B "$study/realloc.py"
python3 -B "$study/check.py" "$out"
python3 -B frames.py
python3 -B "$study/code.py"
bash "$study/packed.sh"
bash "$fresh/wrappers.sh"
taskset -c 2 python3 -B timing.py 1
taskset -c 2 python3 -B timing.py 0
python3 -B report.py "$out"
```
