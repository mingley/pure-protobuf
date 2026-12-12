# Copying a repeated field between generated Rust messages

[Use the generated API](../../guides/codegen.md#copy-a-repeated-field) ·
[Rebuild the comparison](#reproduce) · [What remains](../../gap-audit.md)

## What the comparison measures

PK-32b, A13 and A15. This is a local dev-loop comparison on Linux x86-64.
The hypothesis was that a copy from a known slice could fill a vector in
one pass and reuse its capacity. The [baseline](https://github.com/mingley/pure-protobuf/tree/d2bf3f46cf0cb406d413265c7f86cdd8ac622090)
cleared the destination and pushed each value separately. The
[probe](copy.rs) uses the same generated [Ids and Tags](../../../proto/codec_cases.proto)
and the locked [consumer](../../../tests/proof/codec_benchmark/Cargo.toml)
for both pbrs builds and Prost 0.14.4.

- **Copy.** Both sources are parsed and fully read before timing. Replace the
  field in a fresh message and drop the result. Use `ids_mut().copy_from`
  for pbrs and `Vec::clone_from` for Prost. The IDs include negative values.
- **Reuse.** Warm both destination vectors first, then replace the field
  and expose the result on each iteration. Drop the destination after timing.
- **Round trip.** Parse an existing three-ID destination, replace the field,
  serialize to an owned vector and drop it. The source is already readable.
  Both implementations must return the expected bytes.
- **Tags.** Repeat the fresh copy with short strings, including the
  conversion from views to owned values. Different string representations
  affect this result. Large strings and byte throughput are unmeasured.
- **Controls.** Parse alone, parse and sum every ID, or append one exact
  batch to a fresh destination. Parsing alone leaves work deferred in pbrs.

Each timing block starts a fresh process with 64 warmups. The six blocks
rotate the cases and use every order of baseline, candidate and Prost. The
Prost control runs in the baseline executable. Separate processes count
allocation requests and requested bytes twice over 1,024 operations. A
reallocation charges the full new request. The change in Callgrind Ir
between 1,024 and 2,048 operations estimates instructions per operation.
No retained-heap, peak-memory or tail-latency claim follows from these runs.

## Results

The [runtime change](https://github.com/mingley/pure-protobuf/commit/6b96ce610be38c7e3ae5afba3674b3851e842e60)
cut a fresh copy of 64 integers from six allocation requests to two.
That still costs one extra request and 104 extra bytes compared with Prost.
With warm destination vectors neither peer allocated, yet Prost still
used fewer instructions. Short strings favored pbrs in CPU time and
allocation calls while costing more requested bytes. **No replacement
case reached the 3× Prost goal in all six pairs.**

Local dev-loop results on an AMD EPYC 9V74 VM pinned to CPU 4. CPU is
the median process CPU time per operation across six blocks. Ir is the
rounded instruction estimate. The last column gives the full range of
paired CPU ratios. A value above 1 favors pbrs. [All samples](samples.json)
include wall time, executable hashes and Prost instruction counts.

| Operation | Count | CPU ns, old / new / Prost | Ir, old → new | Calls, old / new / Prost | Bytes, old / new / Prost | Prost / new CPU |
|---|---:|---:|---:|---:|---:|---:|
| Copy | 0 | 28.29 / 27.66 / 11.92 | 295 → 297 | 1 / 1 / 0 | 104 / 104 / 0 | 0.426–0.445× |
| Copy | 1 | 36.40 / 35.47 / 25.82 | 506 → 492 | 2 / 2 / 1 | 136 / 136 / 32 | 0.639–0.794× |
| Copy | 4 | 42.44 / 36.74 / 25.55 | 578 → 530 | 2 / 2 / 1 | 136 / 136 / 32 | 0.101–0.726× |
| Copy | 16 | 102.47 / 37.27 / 26.40 | 1612 → 546 | 4 / 2 / 1 | 328 / 232 / 128 | 0.575–0.746× |
| Copy | 64 | 201.46 / 43.89 / 24.48 | 3190 → 630 | 6 / 2 / 1 | 1096 / 616 / 512 | 0.512–0.574× |
| Copy | 256 | 540.88 / 76.05 / 50.97 | 8217 → 1211 | 8 / 2 / 1 | 4168 / 2152 / 2048 | 0.658–0.811× |
| Reuse | 64 | 113.74 / 13.71 / 7.53 | 1631 → 231 | 0 / 0 / 0 | 0 / 0 / 0 | 0.470–0.572× |
| Round trip | 0 | 99.83 / 99.64 / 33.88 | 1404 → 1406 | 3 / 3 / 1 | 168 / 168 / 32 | 0.314–0.342× |
| Round trip | 64 | 608.52 / 447.17 / 340.35 | 10232 → 7364 | 14 / 11 / 3 | 1888 / 1440 / 800 | 0.737–1.627× |
| Tags | 0 | 27.01 / 26.05 / 8.28 | 228 → 224 | 1 / 1 / 0 | 24 / 24 / 0 | 0.310–0.337× |
| Tags | 16 | 229.50 / 186.34 / 194.99 | 2766 → 1767 | 4 / 2 / 17 | 1368 / 792 / 470 | 1.030–1.445× |
| Tags | 64 | 710.09 / 621.42 / 1494.97 | 7937 → 5940 | 6 / 2 / 65 | 5976 / 3096 / 1910 | 2.385–2.756× |
| Parse | 64 | 123.23 / 123.03 / 283.92 | 1338 → 1338 | 2 / 2 / 5 | 376 / 376 / 992 | 2.249–3.649× |
| Parse + sum | 64 | 346.35 / 332.58 / 284.78 | 5341 → 5341 | 4 / 4 / 5 | 1144 / 1144 / 992 | 0.815–0.861× |
| Append | 64 | 41.89 / 41.06 / 25.60 | 583 → 583 | 2 / 2 / 1 | 616 / 616 / 512 | 0.601–0.638× |

The [longer repeat](repeat.json) alternated the old and new pbrs binaries
over eight pairs per case. Median paired CPU speedups were 4.65× for
64 IDs, 7.07× for 256, 8.60× for reuse, 1.37× for the 64-ID round trip
and 1.13× for 64 tags. All five improved in eight of eight pairs.
The parse-and-sum control split four to four at 0.998×. The short runs
include outliers, particularly at four IDs and on the Prost round trip.
Keep them in the range. This experiment leaves the
[broader survey](../../scoreboard.md#generated-bindings-and-reflection)
and production gates open.

### Why the short cases matter

The [pre-edit baseline](before.json) and [first trial](bulk.json)
show why using `values.extend(src.inner.iter().map(owned))` for every
length was insufficient. Empty copies rose from 295 to 303 Ir and a
one-value copy from 506 to 513. [Adding inline](inline.json) on
`copy_from` left both regressions. The final version clears the vector,
pushes a single value directly and uses the mapped slice iterator for
larger inputs. It retains the original indexed loop for arena storage.

The [check](check.py) verifies those two rejected trials and the final
result against the same baseline binaries. Each target (64 and 256 IDs,
the 64-ID round trip and 64 tags) improved by at least 2% in Ir or
allocation calls. No final case regressed over 1% in Ir, calls or
requested bytes. The empty copy still adds two instructions (+0.68%).
Revert the vector optimization if a repeat confirms a regression above
that limit in these cases, or if replacement or ownership changes.

In the 5,000-copy profiles, including setup and warmup, the
[old main](base.svg) used 16,185,692 Ir. `RepeatedMut::push` accounted
for 72.4% inclusive, including `RawVec::grow_one` at 35.9% of main.
In the [new main](candidate.svg), 1,468,850 of 3,219,702 Ir (45.6%)
were in `copy_from`, with 597,670 in the reservation helper.
The next experiment should isolate packed state setup (104 bytes on an
empty ID copy) from non-packed vector setup (24 bytes on empty tags).
Keep empty, sparse and populated fixtures, read every field and check
serialized bytes and shared ownership. PK-32 still depends on SB-26.

## Correctness

The original generated `repeated bytes` copy failed to compile with
`E0277` because `LazyBytesView` lacked an owned conversion. The
[runtime test](../../../tests/runtime.rs) now copies parsed binary, empty
and 4 KiB values, drops the source, verifies the wire result and clears
the destination. The [growth test](../../../tests/repeated_storage.rs)
observed seven allocation requests on the old path for 256 values. It
now permits one, then zero on reuse. The [arena test](../../../tests/upb_kernel/map.rs)
checks that a rejected enum number does not hide the next valid value.

The commands below passed locally. The guide snippet also ran in a
separate Rust 2024 crate with the checkout as a dependency and build
dependency, using `pbrs::codegen::compile_protos` on the guide schema.
Official generated coverage here is the repeated-accessor suite. No
generator, wire codec, storage layout or unsafe runtime code changed.
Full conformance, Miri and release qualification were outside this check.

```sh
cargo test --locked -p pbrs --lib --test repeated_storage --test google_shared --test runtime --test upb_kernel
cargo test --locked -p pbrs --doc copy_from
cargo test --locked --manifest-path rust_out_shared/Cargo.toml --test accessors_repeated_test
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime --test upb_kernel -- -D warnings
cargo test --locked -p pbrs --test documentation
```

## Reproduce

From the repository root, Python 3.10+ reproduces the reports offline.

```sh
proof=$PWD/docs/evidence/repeated-copy-20261212
python3 -B "$proof/compare.py" --base-only
python3 -B "$proof/compare.py"
python3 -B "$proof/check.py"
python3 -B "$proof/repeat.py"
```

For a new run, use an empty scratch directory on Linux with both commits
available. This capture used CPU 4, rustc 1.100.0, protoc 35.1, Python 3.12.14
and Valgrind 3.24.0. Both optimized builds used thin LTO, one codegen unit
and line tables. The [build](build.sh) reuses the locked counting allocator
and [measurement loop](../repeated-extend-20261212/append.rs). It writes only
to the scratch directory and the normal Cargo cache.

```sh
repo=$PWD
proof=$repo/docs/evidence/repeated-copy-20261212
scratch=$(mktemp -d)
(
  set -eu
  cd "$scratch"
  bash "$proof/build.sh" "$repo" base
  python3 -B "$proof/compare.py" --base-only --run
  bash "$proof/build.sh" "$repo" candidate
  python3 -B "$proof/compare.py" --run
  python3 -B "$proof/repeat.py" --run
  for name in base candidate; do
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="$name.flame" \
      "./$name.cpu" pbrs copy 64 5000
    callgrind_annotate --inclusive=yes "$name.flame" > "$name.txt"
  done
)
```
