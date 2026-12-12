# Can generated packed fields skip the fallback loop?

**GN-02a · dev-loop · December 12, 2026** on [`d674ff7`](https://github.com/mingley/pure-protobuf/commit/d674ff79fae1bbc1c24dfdc5dca51fb846e4e72f).

Keep the current generator. Both alternatives reduced generated source
size. The smaller writer slowed a common single-field write in all
16 longer comparisons.

## Runtime versions

We generated [this schema](list.proto) once per generator variant
at `d674ff7`. We then ran the same three outputs against each of five
published `pbrs` runtimes. The [consumer](main.rs) checks all fourteen
packable types by combining an empty run, a packed value and a separate
unpacked zero.
It verifies lengths, canonical bytes, appending to a nonempty buffer,
clearing every list, then refilling a closed enum and a fixed32 list.

| Runtime | Original generator | Direct write | Helper call |
| --- | --- | --- | --- |
| 0.2.0 | Two missing helpers | Same errors | Same errors |
| 0.2.1, 0.2.2, 0.2.3, 0.2.4 | Passed each | Passed each | Passed each |

On 0.2.0 all three outputs referenced `capture_unknown_with_depth`
and `skip_field_with_number_and_depth`. These are parsing helpers.
The change to writing introduced neither error. This fixture describes
observed behavior only. Follow the [compatibility guidance](../../codegen-compatibility.md#troubleshoot-a-missing-runtime-helper)
for application builds.

## What changed in the experiment

The [generator](../../../src/codegen/encode.rs) asks for packed bytes.
If none are available and the list has values, it also emits code to
sum lengths and write individual values. For the generator's built-in
[storage choices](../../../src/codegen/messages.rs), a nonempty field
already supplies bytes. [Codec tests](../../../src/packed/wire_tests.rs)
exercise all thirteen built-in codecs after parsing, merging, clearing
and pushing a default value. [Generated message tests](../../../tests/runtime.rs)
cover the fourteen types including enum, which shares the int32 codec.
This makes no promise about arbitrary user implementations of `PackedCodec`.

The [direct patch](direct.patch) removes the extra loops only for
`is_packed_scalar` fields. The [helper patch](helper.patch) makes the
same change and calls `encode_len_field`. Each patch applies separately
to `d674ff7`.
Pinned regeneration checked all 13 modules. The six affected generated
test schemas contain 249 `packed_bytes()` sites.

| Variant | Lines across six files | Source bytes | Consumer `.text` bytes |
| --- | ---: | ---: | ---: |
| Original | 117,217 | 5,479,262 | 1,161,037 |
| Direct | 115,327 | 5,382,848 | 1,125,389 |
| Helper | 115,195 | 5,374,928 | 1,125,389 |

The trials produced byte-identical executable `.text` sections here,
both in the timing and allocation builds. The comparison below times
Direct only. Source bytes do not measure compile time, and the section
size belongs to the entire comparison executable.

## Which writes got slower?

We used the [same public operations and input shapes as PK-14e](../packed-sibling-20261212/README.md#same-output-different-cost).
Prost 0.14.4 and pbrs decoded the same inputs before measurement.
Each timed batch wrote 64 outputs, either into existing buffers or new
owned vectors. Each output matched independently constructed bytes.
Edits alternate the first value between 0 and 1. The sibling cases
set and clear a separate int32 list once, outside the timer.

The first column of results gives paired median **Prost CPU / original
pbrs CPU** in [12 rounds](paired.json) of 2,400 batches. Higher is
better for pbrs. The last three columns compare only the two pbrs
executables over [16 longer rounds](long.json) of 10,000 batches in
alternating order. Times are median process CPU ns per operation.

| Operation | Prost / original | Original ns | Direct ns | Direct slower |
| --- | ---: | ---: | ---: | ---: |
| Write empty after clear, reuse | 1.87× | 65.05 | 61.15 | 0/16 |
| Write 16 fixed32 values, reuse | 3.53× | 35.70 | 37.10 | 15/16 |
| Write 16 fixed32 values, owned | 3.32× | 41.50 | 42.95 | 16/16 |
| Write 256 fixed32 values, owned | 5.80× | 50.40 | 51.62 | 15/16 |
| Edit 16 after clearing sibling, reuse | 0.63× | 208.34 | 194.42 | 2/16 |
| Edit mixed fields, reuse | 0.74× | 203.85 | 208.30 | 11/16 |

Only 5 of 20 original cases reached 3× on CPU and elapsed time in
every paired round. The edited list with a cleared sibling still
lost to Prost with Direct (0.66× median CPU ratio). Allocation counts
and requested bytes were unchanged in all 20 writes. This edit took
one allocation of 64 bytes even with a reused buffer.

Callgrind counted 1,981.50 → 1,871.47 instructions per edited write
after clearing a sibling, down 5.55%. Both builds made four wide
varint and twelve fixed codec calls. The [original](base.svg) and
[trial](trial.svg) profiles show a smaller `compute_size` cost.
The 16-value owned write had nearly identical instruction counts
(626.47 → 626.44) despite the repeated timing loss. We have no
confirmed explanation for that loss. All [20 separate first-write
and repeat controls](controls.json) stayed within 1% on instructions.

## Next experiment

[`write_to` generation](../../../src/codegen/parse.rs) emits the
common fields twice so one presence check preserves field-number
order with or without sibling storage. In the [original TestAllTypesProto3 writer](https://github.com/mingley/pure-protobuf/blob/d674ff79fae1bbc1c24dfdc5dca51fb846e4e72f/src/generated/test_messages_proto3.rs#L19929),
lines 19931–20062 and 21156–21287 are identical. Try emitting
those 132 lines once before branching at field 31. Leave later
fields in wire order. Check exact ordering for interleaved fields,
both storage states and unknowns. Repeat the small controls and owned
writes before testing larger payloads. Keep the public codec contract
and existing generated consumers working.

## Reproduce

Read the stored [initial run](baseline.json), paired measurements and
longer check with the existing [reporter](../packed-sibling-20261212/probe.py).

```sh
d=docs/evidence/packed-fallback-20261212
probe=docs/evidence/packed-sibling-20261212/probe.py
for f in baseline paired long; do python3 -B "$probe" "$d/$f.json"; done
python3 -B "$probe" --controls "$d/controls.json"
```

For the version check only, provision the repository's pinned
[compiler and source](../../../scripts/conformance.sh) first. Use
Linux, Git history containing the base commit, GNU patch, Rust,
SHA-256 tools and two new directories. [Generation](replay.sh) writes
to an export. [Version checks](check-versions.sh) download and verify
the five [crate archives](archives.sha256), then build isolated path
consumers. To reuse downloads, set `PBRS_ARCHIVES` to an absolute
directory of `pbrs-0.2.*.crate` files. The checks allow only the
expected 0.2.0 build failure. Logs and Cargo lockfiles stay in the
second directory.

```sh
d=docs/evidence/packed-fallback-20261212
work=$(mktemp -d)
bash "$d/replay.sh" "$work/modules" modules
bash "$d/check-versions.sh" "$work/modules" "$work/consumers"
```

For timings use `bash "$d/replay.sh" "$work/measurements"` with GNU
objcopy and the [earlier prerequisites](../packed-empty-20261212/README.md#replay).
Each build checks bytes with Prost and `protoc` before timing. The
original run reused the [PK-14e](../packed-sibling-20261212/README.md)
baseline binaries after comparing the runtime source, proof consumer,
manifests, locked packages and fixtures byte for byte. Replay builds
them afresh. The initial run used six rounds of 1,500 batches. The
longer comparison reuses instruction and allocation profiles from the
12-round run. Instruction counts subtract eight batches from sixteen
and divide by 512, including verification and loop overhead. Allocation
counts come from a separate build. The call graphs include warmup.

[Tests at `d7c7f0e`](https://github.com/mingley/pure-protobuf/commit/d7c7f0ec7f6edab481dd79d509c5567a31fdc34a)
passed with Rust 1.85 and 1.100. The [conformance report](conformance.json)
covers a clean source export of that commit.
We ran the Google v35.1 runner through Edition 2023, twice for required
cases and once with recommended cases enforced. The opt-in Edition 2024
fixtures used `protoc` 36.1 separately.

This is a shared Linux x86-64 host (AMD EPYC 9V74, glibc 2.41, Rust
1.100.0, thin LTO, one codegen unit, Valgrind 3.24). No dedicated-host
intervals, request tails, direct upb C, generated C++, reflection or
RPC measurements were made here.
