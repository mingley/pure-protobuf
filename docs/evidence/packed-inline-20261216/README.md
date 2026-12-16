# Building packed IDs with an inline setter

**PK-14r · held · December 16, 2026.** Calling
`set_ids(0..16)` on a new generated `Ids` and dropping it took 22.89 ns
with the [trial](natural.patch), down from 31.65 ns on
[`d4465f7`](https://github.com/mingley/pure-protobuf/commit/d4465f741da3aa18d80d0d60659437424d550126).
Prost 0.14.4 still led at 8.74 ns. Keep the current generator.
A 16-ID parse control took 4.43% more CPU in the longer run and 3.80%
more in an independent build with default features.

## Construction

The generator adds `#[inline]` to a packed scalar setter when its field is
stored directly on the message. The compiler can then see the caller's
range length and whether the previous field was empty. The public signature,
runtime calls, storage layout and cold-field setters stay unchanged.
Existing users would need to regenerate bindings for this change.

| Input | Base / trial CPU ns | Prost ns | Base / trial instructions | Paired speedup | Trial vs Prost |
| --- | ---: | ---: | ---: | ---: | ---: |
| Empty | 10.20 / 2.67 | 1.71 | 64 / 40 | 3.792× | 0.647× |
| 16 constant IDs | 31.65 / 22.89 | 8.74 | 380 / 305 | 1.384× | 0.377× |
| 256 constant IDs | 82.84 / 74.09 | 54.34 | 1,275 / 1,132 | 1.136× | 0.754× |
| 16 IDs, runtime count | 32.23 / 22.83 | 10.65 | 381 / 356 | 1.408× | 0.470× |
| 256 IDs, runtime count | 84.33 / 74.73 | 57.68 | 1,276 / 1,251 | 1.124× | 0.770× |

[Raw timings](paired.csv.gz) cover 16 alternating blocks. Times and
within-block ratios are medians. [Before](base.svg) and [after](natural.svg)
show the 16-ID constant range. Eight cases used fewer instructions, and
the other nine matched. Allocation calls and requested bytes matched between
[base](base.json) and [trial](natural.json) on all 17 cases. The instrumented setter still reported
three requests and 256 bytes for 16 IDs.

## Parser and setter controls

The first [longer comparison](controls.json) uses six times the short
iteration counts. Each of 24 blocks rotates the order of two identical
base processes and one trial. The change for each block uses the mean
of its two base times. The table reports median CPU changes.

| Case | 16-block result | 24-block result | Base vs identical base |
| --- | ---: | ---: | ---: |
| Construct 16 constant IDs | −27.73% | −28.32% | −1.17% |
| Construct 256 constant IDs | −11.93% | −12.39% | +0.06% |
| Build RPC message with cold ID field | +0.86% | +0.16% | +0.63% |
| Parse 16 and drop | +4.66% | **+4.43%** | +2.02% |
| Parse 256 and drop | +0.23% | +1.16% | −1.26% |
| Parse two segments of 8 | +1.78% | +0.06% | −0.98% |
| Parse, append and serialize | +3.48% | +1.71% | −1.24% |
| Serialize cached payload | +3.23% | −0.02% | +0.09% |

The 16-ID parse lost 18/24 CPU pairs and 19/24 elapsed pairs. Its elapsed
time rose 4.91%. Both constant-range setters won 23/24 pairs on both
clocks. The two runtime-length setters won 24/24 with 30.05% less CPU
at 16 IDs and 11.58% less at 256.

## A separate build with default features

The first build used the [same features as the first-push comparison](../packed-push-20261216/README.md#build-and-replay).
The [second build](prepare-full.sh) enabled the default features of
pbrs including conformance. It links a single pinned runtime to both
sets of generated files. The build script checks the default generator's
output against the saved original, then installs each generated module
for comparison. Their only difference is the attribute on
`Ids::set_ids`.

One driver mixes the same operations as the first comparison. The other
builds input bytes with Prost and only parses and drops pbrs messages in
the timed window. It never calls the setter. The latter two executables
are byte-identical.

[The default build](full/controls.json) used the same 24-block schedule.
A1 and A2 denote the two baseline processes. The table lists process
medians in ns and median paired changes relative to each block's mean
baseline. A/A compares A2 to A1.

| Case | CPU ns A1 / A2 / trial | A/A CPU | Trial CPU | Trial elapsed |
| --- | ---: | ---: | ---: | ---: |
| Construct 16 IDs | 32.41 / 32.70 / 23.70 | −0.10% | −26.32% | −26.33% |
| Construct 256 IDs | 85.47 / 84.39 / 75.40 | +0.48% | −12.17% | −12.16% |
| Mixed, parse 16 and drop | 50.92 / 50.99 / 53.02 | +2.06% | **+3.80%** | **+4.02%** |
| Mixed, parse 256 and drop | 75.72 / 74.37 / 75.28 | −1.39% | −0.11% | +0.21% |
| Parse only, 16 IDs | 53.80 / 53.49 / 52.38 | +0.36% | −1.83% | −1.93% |
| Parse only, 256 IDs | 74.94 / 75.96 / 75.46 | +1.00% | +0.47% | +0.72% |
| Cached serialization | 22.41 / 22.47 / 22.35 | +0.44% | +0.29% | +0.33% |
| Parse, append and serialize | 186.79 / 183.10 / 182.39 | −1.93% | −1.67% | −1.66% |

The isolated comparison shows how much identical programs can vary.
It does not explain the repeatable cost in applications that also call
the setter. No cgroup throttling was recorded in these runs. An
[earlier experiment](../packed-setter-layout-20261207/README.md) found
that changing linker placement could reverse parse results. Future
trials should retain the mixed applications alongside the isolated check.

## Code placement and size

[Disassembly](assembly.py) of both mixed builds found the same normalized
instructions in the parser loop, merge, wire-slice construction and two
drop routines. For example the first build's 66-instruction parse loop
moved from [`0x2bb00`](base.time.asm.json) to
[`0x2bf10`](natural.time.asm.json). The 851-instruction merge moved
from `0x37bf0` to `0x38710`. Normalization removes virtual addresses, RIP
displacements and address comments while keeping branch symbols. This
comparison cannot establish why times changed.

| Executable | Base .text bytes | Trial .text bytes | Change |
| --- | ---: | ---: | ---: |
| Mixed, both feature configurations | 353,613 | 356,301 | +0.760% |
| Separate eight-type consumer | 352,135 | 352,295 | +0.045% |
| Parse only | 277,877 | 277,877 | 0% |

The [eight-type consumer](suite.rs) checks constants, runtime ranges,
copied slices, moved vectors, arrays, filtered inputs, replacement
after parsing and empty assignment. Other setters including a cold packed
field, scalar fields, strings, bytes and a child message used 22,338
instructions as a group on both builds. This small standalone suite and
the [text sizes](results.json) cannot bound growth in a larger application.

## Replay

From this directory, use `bash replay.sh` for the saved samples or the
following command for fresh builds. Choose an idle CPU and an unused path.

```sh
taskset -c 2 bash replay.sh "$(mktemp -d)/fresh"
```

Use the [Linux dependencies](../packed-split-20261216/README.md#replay),
GNU binutils and patch. This run used Rust 1.100.0, release thin LTO with
one codegen unit, build dependencies at opt-level 0, and Valgrind 3.24
on CPU 2 of a shared AMD EPYC 9V74. Both libraries verify matching values
and wire output before each timed window. Callgrind counts use the
difference between 500 and 1,000 operations divided by 500. The counting
build checks calls and requested bytes twice at 2,000 iterations each.
The 140-case survey and the fixed32 replacement study remain separate.
