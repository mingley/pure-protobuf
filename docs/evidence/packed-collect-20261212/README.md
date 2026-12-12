# Can a packed setter skip the intermediate vector box?

**PK-14j · dev-loop · December 12, 2026.** Keep the current generator
and runtime. [Direct collection](collect.patch) saved one allocator call
when copying or moving a batch on both tested compilers. It missed the
timing limits on other writes and required a trait implementation
absent from every published 0.2.x runtime we tested.

For an existing application, [move an owned vector or refill a decoded field](../../benchmarks.md#replace-or-refill-a-packed-field).
For a runtime upgrade, [check your old bindings first](../../codegen-compatibility.md#test-a-runtime-upgrade-with-frozen-bindings).

## Replace a field and encode once

The [generated callers](../packed-replace-20261212/replace.rs) use
`TestAllTypesProto3.packed_fixed32` at
[`c9e6fb6`](https://github.com/mingley/pure-protobuf/commit/c9e6fb6b3860e384fb6284bdecad85fbcc7cb7a1)
and Prost 0.14.4. Both start with a populated message, change the same
values and encode into a reusable output. Each row matches ownership.
Copy reads a slice. Move transfers a prepared vector. Refill clears and
extends the current vector. Each output must match independent wire bytes.

| Update | Words | CPU ns, current / trial / Prost | Prost ÷ current, CPU / wall | Prost ÷ trial, CPU / wall | Allocation calls, current / trial / Prost |
| --- | ---: | ---: | ---: | ---: | ---: |
| Copy | 16 | 183.36 / 164.73 / 235.55 | 1.289 / 1.297 | 1.447 / 1.454 | 4 / 3 / 1 |
| Copy | 256 | 238.29 / 238.62 / 497.85 | 2.048 / 2.066 | 2.061 / 2.081 | 4 / 3 / 1 |
| Move | 16 | 181.53 / 181.23 / 252.28 | 1.371 / 1.383 | 1.423 / 1.431 | 3 / 2 / 0 |
| Move | 256 | 240.21 / 201.17 / 500.33 | 2.328 / 2.356 | 2.573 / 2.606 | 3 / 2 / 0 |
| Refill | 16 | 140.82 / 136.92 / 233.14 | 1.648 / 1.669 | 1.686 / 1.698 | 1 / 1 / 0 |
| Refill | 256 | 185.75 / 169.10 / 505.06 | 2.695 / 2.744 | 3.018 / 3.096 | 1 / 1 / 0 |

**No current row reached a median of 3×.** Only the trial's 256-word
refill did, with 7/12 pairs at 3× on both clocks. That caller bypasses
the changed setter. It cannot establish a 3× setter speedup.

The [driver](../packed-replace-20261212/measure.py) rotates process
order and shuffles cases. Times are medians of 12 process averages.
Ratios are medians of [paired ratios](replace.json). Each process
times 2,400 batches of 64 after warm-up, including disposal of previous
values. Preparing inputs, clearing outputs and verifying bytes happen
outside the timer. These are batch averages on a shared host.

## Where the allocation went

The generated setter collects a [`Repeated`](../../../src/repeated.rs)
which boxes a vector. [`Packed::from_repeated`](../../../src/packed.rs)
immediately takes it back out. The trial implements `FromIterator` on
`Packed` and emits `collect()` for all repeated setters. It retains
`from_repeated` for existing generated code.

- The [timing executable](calls.json) on Rust 1.100.0 and its
  [1.85.0 counterpart](calls-msrv.json) each lost two `malloc(24)`
  sites, one for copy and one for move. See the [disassembly procedure](../packed-replace-20261212/README.md#where-did-the-extra-allocation-come-from)
  for the two `*.replace.cpu` binaries. [Callgrind counts](../packed-replace-20261212/calls.py)
  subtract 8 batches from 16 and exclude one prepared allocation per move.
- The [retained bytes](replace.json) matched between pbrs builds.
  With 16 words, copy retained 168 bytes before encoding and 232 after.
  After a 5 MB batch, refilling with 16 words retained 5,000,168 bytes
  after encoding. The saved temporary box did nothing to reduce that.
- The [baseline](baseline.json) and [before](base.svg) and [after](trial.svg)
  profiles cover a separate caller building a range and writing it.
  Across 20 range and parse controls, instruction counts changed by
  less than 0.05% on [stable](controls.json) and [MSRV](controls-msrv.json).
  Those controls include first and repeated writes to owned and reused buffers.

## Timing limits and control run

The [28 small writes](paired.json) stayed within 0.02% on instructions
with identical allocation counts and bytes. Five exceeded 2% extra CPU
and elapsed time. In [16 longer rounds](long.json) five exceeded the
same limit, with two cases in common. With a [mixed message and earlier fields](../writer-prefix-20261212/README.md#measured-writes)
and reused output, the trial lost 13/16 CPU pairs.

Among [60 large writes](large.csv.gz), 17/40 default and 8/20
[heap controls](../packed-fixed-20261212/README.md#why-check-the-allocator)
exceeded 2% extra CPU time. Elapsed time gave the same counts. The
separate allocation build saved one 24-byte allocation in all 12 fresh
build-and-write cases. The other 48 matched.

**How noisy was this host?** We repeated the six replacement cases
with both pbrs labels pointing to the very same executable. In this
[identical-binary control](identical.json), median base/trial CPU ratios
ranged from 0.926 to 1.115. The 256-word refill gave 1.115 here and
1.111 in the actual experiment. This screen cannot reliably attribute
a 2% timing change to the patch. The acceptance limits stay in place.

## Can existing bindings still run?

Yes for the fixtures we tested. The [regression at `1848166`](https://github.com/mingley/pure-protobuf/commit/1848166e6514fe0f54b065414eb8ec28a9703cb9)
checks a frozen v1 setter after serialization, replacement, empty input
and an append, including exact bytes and a v2 read. The frozen test,
[interrupted collection](../../../tests/runtime.rs) and [moved capacity](../../../tests/repeated_storage.rs)
passed on the current runtime on both compilers and on the trial on
Rust 1.100.0. With [a renamed dependency](renamed.rs), both generators'
bindings passed on the trial runtime for all 14 packable types, including
explicit defaults, appending to a nonempty buffer and empty replacement.
We ran this consumer with `std` on Linux and checked its `alloc-only`
library for `thumbv7em-none-eabi`.

The [inverse test](versions.tsv) runs the [same consumer](../packed-fallback-20261212/main.rs)
against [pinned published runtimes](../packed-fallback-20261212/archives.sha256).
New generated code on an older runtime is [unsupported](../../codegen-compatibility.md#7-generated-code-and-runtime-evolution-matrix).

| Runtime | Current generator | Trial generator |
| --- | --- | --- |
| 0.2.0 | Two missing parsing helpers | Same errors plus 14 setter errors for missing `FromIterator` |
| 0.2.1 through 0.2.4 | Passed each | All 14 setter sites failed on each runtime |

The trial cut the six generated test message files from 5,479,262 to
5,473,535 source bytes. The 14-field fixture shrank from 55,758 to
55,268 bytes. Both builds checked all 13 bundled bindings and passed
Google's v35.1 required suite twice and recommended once through
Edition 2023, with 5,631 binary and JSON cases plus 909 text cases per pass.

## Next experiment

Start with the first write of a newly built 5 MB field into reused
output. Under the default allocator the current build and write took
3,962 µs median CPU versus 1,768 µs for Prost. The allocation builds
requested **10,000,128 vs 5,000,000 bytes**. The trial still needed
10,000,104 bytes. Unchanged repeats used zero allocations on both sides.

Measure `serialized_len()` against Prost `encoded_len()` alone and
then together with the first write. Separate built, parsed and edited
messages. Track the payload allocation through both steps and through
1, 2 and 8 sends per update. [Deferring it until the write](../packed-edits-20261212/README.md#why-the-runtime-stays-unchanged)
did not reduce total bytes. Include read-only forwarding, both outputs,
the [small regressions](../packed-empty-20261212/README.md#why-the-changes-stayed-out)
and identical-binary controls on isolated cores before another writer change.

[PK-14k measured this sequence](../packed-size-20261212/README.md).
On a newly built 5 MB field, the explicit size check made the entire
payload allocation. The subsequent write reused it. The comparison
includes 1, 2 and 8 writes, both outputs and allocator controls.

## Replay

From the repository root, recheck the saved data offline with Python
3.12 and run the three focused tests.

```sh
d=docs/evidence/packed-collect-20261212
bash "$d/replay.sh"
cargo test --locked -p pbrs --test codegen_compat --test runtime --test repeated_storage packed_setter
```

Fresh runs need a checkout containing `c9e6fb6`, the [Linux prerequisites](../packed-empty-20261212/README.md#replay),
the pinned Google [source and tools](../../../scripts/conformance.sh),
Rust 1.85.0 and the stable Thumb target. Run sequentially on an idle host.
The archive check downloads the five published crates unless `PBRS_ARCHIVES`
points to a directory containing them. It verifies their checksums.

```sh
work=$(mktemp -d)/setters
bash "$d/replay.sh" generate "$work"
bash "$d/renamed.sh" "$work"
bash "$d/versions.sh" "$work" "$work/versions"
bash "$d/replay.sh" stable "$work"
bash "$d/replay.sh" minimum "$work"
```

The [replay](replay.sh) rebuilds the plugins and consumer binaries in
the new directory. It leaves your runtime and generated files alone.
Local measurements used Linux x86-64, Intel Xeon Platinum 8573C,
glibc 2.41, Valgrind 3.24 and thin LTO with one codegen unit. Timings
used Rust 1.100.0 only. Individual latency tails, Arm, reflection,
direct C kernels and gRPC need separate measurements.
