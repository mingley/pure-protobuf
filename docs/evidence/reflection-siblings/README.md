# Why mixed reflected writes still allocate four times

**PK-18k · local dev-loop study · December 13, 2026.** Keep
[the writer at `1d73b97`](../reflection-packed-child/README.md).
Reserving spare capacity saved one allocation on two mixed messages
but requested more bytes in **seven of eight** extra layouts.
The patches here are experiments. The crate and its API are unchanged.

**For callers.** If you can reuse a destination, call
[`DynamicMessage::encode`](../reflection-preflight/README.md) and clear
the buffer between messages. Both mixed inputs below used zero allocation
requests on reuse. For a fresh vector, `serialize()` grows it as fields
arrive. The size of that vector and the sum of allocation requests are
different quantities.

## Check the evidence without building

From the repository root with Python 3.12, GNU sed and Bash, run

```sh
study=docs/evidence/reflection-siblings
python3 -B "$study/check.py"
bash "$study/study.sh"
bash "$study/study.sh" --csv > /tmp/reflection-siblings.csv
```

The first command shows the allocation sequence, separates allocator
instructions and lists the counterexamples. The second reports 3×
threshold crossings and flags CPU losses where the current-to-growth
CPU time ratio falls below 0.95. The CSV covers every comparison in
1,248 rows across both builds.
`current` is the shipping baseline, `direct` reserves a packed child
upfront, `growth` also reserves extra space on large packed appends,
and `peer` is `prost-reflect` 0.16.5 with Prost 0.14.4. These are dynamic
writers. Generated bindings, the Google kernel and gRPC need separate
results.

## Which field caused the last allocation?

The [fixtures](../reflection-short/inputs.py) have three packed IDs
including −1, then packed fixed32 words, packed doubles, two booleans
and a two-byte string. At 15 elements the first three fields fill
14 + 62 + 122 = 198 bytes. The last eight bytes trigger a doubling to
396. At 16 elements, the doubles' length prefix also grows by a byte.

| Fresh output | Wire bytes | [Current requests](current.trace) | [Growth trial](growth.trace) | [Peer](peer.trace) |
| --- | ---: | --- | --- | --- |
| 15 words and doubles | 206 | 14 → 76 → 198 → 396 | 14 → 83 → 239 | 206 |
| 16 words and doubles | 219 | 14 → 80 → 211 → 422 | 14 → 87 → 254 | 219 |
| Child with 256 words | 1,030 | 8 → 1,030 | 1,030 | 1,030 |

The [growth trial](growth.patch) requests extra capacity only when a
packed append exceeds an existing buffer's capacity. It allows half
the previous capacity, capped at 64 extra bytes per hint. The hypothesis
was that leaving room for siblings would avoid the final reallocation
and make the [one-request child](../reflection-packed-child/direct.patch)
viable. The [direct-only control](direct.trace) still makes four
requests on each mixed input.

- Total requested bytes fell from 684 to 336 and from 727 to 355.
  The [allocation trace](trace.sh) meters a single fresh write after
  parsing. It independently checks the sums from the 64-write batches.
  It counts the new layout on reallocation. It does not measure peak
  memory or allocator-internal copies.
- [Payload slice counts](growth.csv) matched [current](current.csv)
  and [direct](direct.csv) for all 52 fresh and 52 reused writes.
  The 15-element case emitted 18 slices totaling 192 bytes. The
  16-element case emitted seven totaling 206. The [counter](../reflection-fresh/emissions.rs)
  excludes individual byte writes.

## Why reject the change?

The [extra cases](trailing.py) keep the packed fields fixed and vary
the final scalar. The first column counts one-byte IDs before 256 words.
For the final two rows, 126 IDs precede 64 words and packed doubles.
Each cell gives requests and total requested bytes per fresh write.

| Layout | Current | Growth trial |
| --- | ---: | ---: |
| 3 IDs, no suffix | 2 / 1,040 | 2 / 1,044 |
| 3 IDs, 8-byte string | 3 / 3,104 | 3 / 3,116 |
| 3 IDs, 65-byte string | 3 / 3,104 | 3 / 3,116 |
| 128 IDs, no suffix | 2 / 1,289 | 2 / 1,353 |
| 128 IDs, 8-byte string | 3 / 3,605 | 2 / 1,353 |
| 128 IDs, 65-byte string | 3 / 3,605 | 3 / 3,797 |
| 126 IDs, 8 doubles | 3 / 1,289 | 3 / 1,481 |
| 126 IDs, 10 doubles | 3 / 1,289 | 3 / 1,481 |

The [raw totals](trailing.json) confirm the risk. An unused 64-byte
hint can also add 128 bytes to the next doubling. With ten doubles the
requests follow 128 → 387 → 774 versus 128 → 451 → 902. That is
**192 extra requested bytes** with no reduction in allocation count.
The original 156 operations and 52 extra short writes missed this case.

Two alternatives also failed the [instruction limit](../../plan/world-class/README.md).

- [Planning up to eight fields](joined.patch) used one request for
  both mixed messages and cut instructions by 34–36%. On
  [shorter records](joined-wide.json) the extra walks added up to 50%
  for scalar-only messages. A late unsupported field could force the
  general writer to repeat the descriptor lookups.
- [Looking ahead](look.patch) used length hints from scalar and
  fixed-width siblings without rescanning packed elements. It checked
  every dynamic variant during the actual write. It cost 1.93% and 1.50%
  more instructions on the targets. In total, [31 of 156](look.json)
  exceeded the 1% limit.

## How much does fixture order matter?

All counts below are rounded Callgrind instructions per fresh write.
Each cell splits allocation and other work. [Attribution](orders.py)
counts an instruction once when its recorded stack contains a Rust or
system allocator function. Other work includes vector bookkeeping,
the writer and the harness. Callgrind retained 12 callers. The
[profiles](current.svg) show the baseline, [direct](direct.svg) and
[growth](growth.svg) paths for the 15-element case.

| Elements, order | Current | Direct | Growth | Peer |
| --- | ---: | ---: | ---: | ---: |
| 15, original | 1,437 / 1,935 | 1,748 / 1,931 | 1,116 / 1,880 | 118 / 9,778 |
| 15, child last | 1,442 / 1,935 | 1,442 / 1,931 | 998 / 1,880 | 118 / 9,778 |
| 15, first | 1,186 / 1,935 | 1,186 / 1,931 | 911 / 1,880 | 118 / 9,778 |
| 16, original | 1,459 / 1,808 | 1,730 / 1,804 | 1,106 / 1,753 | 118 / 9,789 |
| 16, child last | 1,550 / 1,808 | 1,550 / 1,804 | 1,131 / 1,753 | 118 / 9,789 |
| 16, first | 1,742 / 1,808 | 1,742 / 1,804 | 856 / 1,753 | 118 / 9,789 |

The [orders](orders.json) use the same binaries. Each mixed case
also ran first in its own fresh process, after startup, validation and
warm-up. The child-last order exchanges the child and final control.
The growth trial saved 55 non-allocator instructions per target in
all orders. Most savings came from the allocator. The direct-only
penalty reappeared in the original order. These results do not isolate
an allocator policy.

## CPU and latency

Linux x86-64, AMD EPYC 9V74, CPU 2, Rust 1.100.0. Each side writes the
same parsed values to an owned vector. Ranges span two release builds
with debug information levels 1 and 0. Values are medians of paired
time ratios over 12 rounds per build, using the original order. Larger
ratios favor the denominator.

| Fresh write | CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: |
| 15, peer / current | 3.83–3.86 | 3.83–3.86 | 3.64–3.66 | 3.56–3.60 |
| 16, peer / current | 3.84–3.96 | 3.84–3.96 | 3.64–3.66 | 3.53–3.64 |
| 15, current / growth | 1.24–1.28 | 1.24–1.28 | 1.24–1.25 | 1.24–1.28 |
| 16, current / growth | 1.17–1.21 | 1.17–1.21 | 1.18 | 1.16–1.25 |
| 15, peer / growth | 4.79–4.94 | 4.79–4.94 | 4.54–4.55 | 4.23–4.71 |
| 16, peer / growth | 4.61–4.68 | 4.61–4.68 | 4.30 | 4.18–4.31 |

- Four more balanced rounds per alternate order and build put the
  first-in-process CPU ratio of current / growth at 1.15–1.16 for
  15 and 1.38–1.49 for 16. With the child last it was 1.30–1.36 and
  1.35–1.36. The 256-word child reached only 2.76–2.80× the peer's
  speed on CPU with growth. The 16 KiB scalar child retained one
  request and 1.99–2.05× peer speed.
- Of 52 cases, current cleared 3× for **32 fresh, 41 reused, 20 size**
  on CPU, elapsed, p50 and p99 in all six original-order blocks.
  Growth cleared 35, 41 and 21. Seven doubles lost the fresh threshold.
  Expanded-field sizing used about 27% more CPU in the default release
  build. Four-level reuse used about 5% less CPU in both builds. Empty
  sizing moved in opposite directions. See the [debug 1](samples-1.json.gz)
  and [debug 0](samples-0.json.gz) samples for all losses.
- The [growth binary](frames.json) grew by 168 text bytes. The largest
  stack pointer offset in `serialize`'s unwind record remained 528 bytes.
  This does not establish peak stack use.

## Correctness and next experiment

The [wire test](test.patch) passes on the baseline and with
[growth](growth.patch). It mixes a wrong value into a packed field and
checks unknowns, size, fresh output, append and every split of a fixed
buffer at 15 and 16 doubles. The growth trial passed 427 focused tests,
strict Clippy and 220 reflection-only tests on each of Rust 1.85 and 1.100.
Its [v35.1 result](conformance.json) covers Edition 2023, with 5,631
binary/JSON and 909 text successes on each of the two required passes and
the recommended pass. `dirty_source` is true because the patches were
applied to `a10ef1c`. The [clean shipping result](../reflection-packed-child/conformance.json)
belongs to the unchanged runtime at `1d73b97`.

**PK-18l.** Try staging one already-sized packed field until the next
field is known. A pair with a single exact reservation can avoid a growth
without guessing about later fields. Count both length and value passes.
Keep storage bounded, flush before unsupported fields or unknowns, and
skip recursive sizing. Compare against the shipping writer. Include the
eight trailing layouts and the [extra short records](spread.py) in the
regression checks from the start. Reject increases in requested bytes or
counts and instruction regressions above 1%.

## Repeat the experiment

Use the [PK-18h consumer setup](../reflection-preflight/README.md#check-the-results)
on Linux x86-64 with Rust 1.100.0, cached locked dependencies, Valgrind
3.24.0, GNU binutils, `protoc` 35.1, Python 3.12 and protobuf 7.35.1.
Select one available CPU. The following runs in a scratch directory.
The canonical commands above for reading the archive need no Rust build.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-siblings"
base="$study/../reflection-child"
prev="$study/../reflection-preflight"
fresh="$study/../reflection-fresh"
child="$study/../reflection-packed-child"
ref=a10ef1c72d0e424b73fe5f43d663a417681cfac6
out="$(mktemp -d)/measure"
export CARGO_NET_OFFLINE=true
bash "$base/prepare.sh" "$out"
cd "$out"
bash "$study/study.sh" --prepare
for build in "$base/build.sh" "$prev/release.sh" "$fresh/emissions.sh" "$study/trace.sh"; do
    bash "$build" current "$ref"
    bash "$build" direct "$ref" "$child/direct.patch"
    bash "$build" growth "$ref" "$study/growth.patch"
done
python3 -B profile.py peer
bash "$study/flames.sh" current growth direct
python3 -B frames.py
for backend in upb python; do
    PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=$backend python3 -B "$base/check_inputs.py"
done
bash "$base/check_consumer.sh"
bash "$child/packed.sh"
bash "$fresh/wrappers.sh"
taskset -c 2 python3 -B timing.py 1
taskset -c 2 python3 -B timing.py 0
taskset -c 2 python3 -B "$study/orders.py"
python3 -B "$study/trailing.py"
for side in look joined; do
    bash "$base/build.sh" "$side" "$ref" "$study/$side.patch"
done
python3 -B "$study/spread.py" current joined look growth
python3 -B "$study/check.py" "$out"
python3 -B report.py "$out"
```

The [extra screen](spread.py) fills the same 52 input slots with
two to nine fields, including single-value runs, expanded tails,
scalar-only records and nested fallbacks. Compare instruction ratios
within a slot. Six slots retain the short depth batch of 16 writes.
All others use 256.

To run just the wire test, use a disposable checkout at `a10ef1c` with
the evidence directory available at `$study`. Run the first test before
adding the optimization patch.

```bash
git apply "$study/test.patch"
cargo test --locked -p pbrs --test dynamic reflected_packed_growth
git apply "$study/growth.patch"
cargo test --locked -p pbrs --lib --test dynamic --test dynamic_required_merge \
  --test depth --test conformance_json_output --test differential_binary \
  --test runtime --test google_shared
./scripts/conformance.sh
```
