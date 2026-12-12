# Replace or refill a packed fixed32 batch?

**PK-14h · dev-loop · December 12, 2026.** For a decoded field with a
steady batch size, [refill its vector](../../benchmarks.md#replace-or-refill-a-packed-field).
After a size spike, replacing it can free megabytes. None of the six
replacement workloads reached 3× Prost. The [setter experiment](direct.patch)
saved work on replacement but missed the timing guard on other writes.
The runtime stays unchanged.

## Change the values and encode once

The [consumer](replace.rs) uses the generated `TestAllTypesProto3` in
[pbrs at `51e6084`](https://github.com/mingley/pure-protobuf/commit/51e6084639b341bf9440d63a2a7d7762bbbc2c66)
and Prost 0.14.4. Both update a populated message, then encode into a
reused output. **Copy** takes a borrowed slice and replaces the vector.
**Move** transfers a prepared owned vector. **Refill** clears and extends
the existing vector from the slice. The last word alternates between
`n - 1` and `u32::MAX`. Every output must match independent wire bytes.

| Input | Words | CPU ns, pbrs / Prost | Prost time ÷ pbrs time, CPU / wall | Allocation calls, pbrs / Prost |
| --- | ---: | ---: | ---: | ---: |
| Copy | 16 | 122.10 / 142.78 | 1.15 / 1.16 | 4 / 1 |
| Copy | 256 | 175.07 / 315.14 | 1.81 / 1.82 | 4 / 1 |
| Move | 16 | 118.61 / 137.97 | 1.17 / 1.17 | 3 / 0 |
| Move | 256 | 160.67 / 331.04 | 2.04 / 2.07 | 3 / 0 |
| Refill | 16 | 87.76 / 133.28 | 1.53 / 1.55 | 1 / 0 |
| Refill | 256 | 126.78 / 305.91 | 2.42 / 2.45 | 1 / 0 |

[Times](replace.json) are medians of 12 process averages. Ratios use the
median of paired ratios. The [driver](measure.py) shuffles cases, rotates
process order and runs 2,400 batches of 64 messages after one warm-up.
Input preparation, clearing output buffers and verification are outside
the timer. Dropping the old values and encoded bytes is inside it.
Prost runs in the base executable. Compare like input ownership within
each row. The [range and edit measurements](cycles.json) use a separate
driver that starts with empty messages. With 256 words and reused output,
setting a range and writing reached 1.74× Prost CPU, versus 5.99× on
an unchanged repeat. A repeat alone misses the cost of populating the field.

[Allocation traces](calls.json) cover the actual optimized timing binaries.
[Subtracting eight batches from sixteen](calls.py) cancels setup and
warm-up. Divide by 512 and subtract one prepared input allocation for
moves. The refill allocation in pbrs was in `packed_bytes`. The
[separate range benchmark](../packed-cache-20261212/README.md#check-the-timing-binary)
had different allocation counts. [Its traces](allocations.json) confirm
that counts depend on the compiled caller.

## After a large batch

A separate counting build measured live requested bytes above an empty
message, excluding input and preallocated output. We did not measure
process RSS or peak memory. Both implementations
dropped all the measured storage when the message was dropped.

| Values after each update | pbrs copy | pbrs refill | Prost copy | Prost refill |
| ---: | ---: | ---: | ---: | ---: |
| 1,250,000 | 10,000,104 | 10,000,104 | 5,000,000 | 5,000,000 |
| 16 | 232 | 5,000,168 | 64 | 5,000,000 |
| 0 | 0 | 5,000,104 | 0 | 5,000,000 |
| 16 | 232 | 5,000,168 | 64 | 5,000,000 |

These are post-encode bytes. Before encoding the first batch, pbrs held
5,000,104 bytes. The cached payload added 5,000,000. The [raw samples](replace.json)
also cover shrinking from 4,096 words. Retained capacity can be useful
if another large batch arrives soon.

## Why keep the current setter?

The [trial](direct.patch) initializes the decoded cell from the supplied
vector. [Callgrind on Rust 1.100](controls.json) counted 3.48–4.64% fewer
whole-iteration instructions for fresh construction and encoding at
16 and 256 words across both outputs. Compare the [before](base.svg)
and [after](trial.svg) profiles. On [Rust 1.85](msrv.json) those counts
**rose** 0.24–0.33%. No small control crossed the 1% instruction limit.

Copy and move each saved one allocation in the replacement executable.
Their median base/trial CPU ratios were 1.17–1.23. The 16-word refill
slowed down. Across [28 generated writes](paired.json), ten exceeded
the 2% CPU regression limit. In the [longer run](long.json), seven still
exceeded it. The empty reused write lost 13/16 pairs at 33.79 vs 35.51
median CPU ns. [Large inputs](large.csv.gz) showed the same allocation
counts and bytes but CPU losses over 2% in 4/40 default cases and 2/20
[heap controls](../packed-fixed-20261212/README.md#why-check-the-allocator).
This shared-host screen cannot establish the cause of the timing changes.

## Where did the extra allocation come from?

In the base replacement executable, both copy and move called `malloc(24)`
from [`Repeated::from_vec`](../../../src/repeated.rs) to box the vector.
Both then called `Packed::from_repeated` out of line. In the trial and the
base range executable the converter was inlined, the 24-byte calls were
absent and the 104-byte packed field allocation remained. Check the call
sites in the fresh run directory on x86-64 Linux with GNU binutils.
Compiler changes can alter these instruction sequences.

```sh
for bin in base.replace.cpu trial.replace.cpu base.cycle.cpu; do
  echo "$bin"
  objdump -Cd "$bin" | awk '/<(replace|cycle)::main>:/ {body=1} /^$/ {body=0}
    body && /\$0x(18|68),%edi/ {getline; if (/malloc@/) {sub(/:$/, "", $1); print $1}}' |
    xargs -r addr2line -ifCe "$bin" | grep -E '::(from_vec|from_repeated)$|/src/(packed|repeated).rs'
done
```

**Next experiment.** Check whether inlining the conversion alone removes
one allocation without changing the decoded cell. Preserve the [original
field on interrupted collection](../../../tests/runtime.rs) and
[spare capacity on append](../../../tests/repeated_storage.rs). Repeat
the empty, one-word and prefix controls before considering a runtime change.

## Replay

Read the saved measurements with Python 3.12. The two Cargo commands run
the regression tests from [`61c4c12`](https://github.com/mingley/pure-protobuf/commit/61c4c123067411ebc92b220cfdf60671f022d589).

```sh
d=docs/evidence/packed-replace-20261212
python3 -B "$d/measure.py" "$d/replace.json"
python3 -B "$d/calls.py" "$d/calls.json"
bash "$d/replay.sh"
cargo test --locked -p pbrs --test repeated_storage packed_from_repeated
cargo test --locked -p pbrs --test runtime packed_setter_preserves
```

For fresh runs use [the Linux prerequisites](../packed-empty-20261212/README.md#replay)
and [Google's pinned build](../../../scripts/conformance.sh). Run
`bash "$d/replay.sh" "$(mktemp -d)/writes"` and, for the minimum compiler,
`bash "$d/replay.sh" "$(mktemp -d)/writes" --msrv`. The script exports
the base, checks the locked peer dependencies and applies the patch in
the new directory. The original run reused the base range binaries and
the large-input counting binary from [PK-14g](../packed-cache-20261212/README.md)
after checking identical sources. Both runtimes passed Google's v35.1
required and recommended suites through Edition 2023 locally.

This run used a shared Linux x86-64 AMD EPYC 9V74 host, glibc 2.41,
Valgrind 3.24 and Rust 1.100.0 release builds with thin LTO and one
codegen unit. Request tails, Arm, other schemas, direct C and C++ kernels,
reflection and gRPC require separate measurements.
