# First read and first write of nine packed IDs

**PK-04av · local dev-loop measurements · December 14, 2026.**
For nine `int32` IDs that each fit in one byte, the updated
[runtime](https://github.com/mingley/pure-protobuf/commit/1a92258eba9aba39078d343044a2596010f3db76)
allocates the decoded ID vector once. A first write of an unread
field benefits too. It needs three requests, down from five. Existing
generated bindings pick up the change with a runtime update.

**Try the saved comparison.** From the repository root, compare
writing an already parsed message with parsing, reading, forwarding
or editing it. These commands need only Python.

```sh
study=docs/evidence/packed-short-read-20261214
python3 -B "$study/short.py" report shareshortfirst9
python3 -B "$study/short.py" report shareshortread9
python3 -B "$study/short.py" report shareshortforward9
python3 -B "$study/short.py" report shareshortreadedit9
python3 -B "$study/short.py" report --all
python3 -B "$study/short.py" recheck
```

## What changed?

The [previous measurement](../packed-decode-capacity-20261214/README.md#next-experiment)
found that nine one-byte IDs cost 132 requested bytes on the first
write. The [baseline](https://github.com/mingley/pure-protobuf/commit/6a68fdab7192fdc2b795b5925e5f3b06c98342d7)
reproduced this with nine copies of `127`. Our hypothesis was that
checking all nine bytes before decoding could remove both growth
steps and reduce instructions on the first read and write.

| First write after parsing | Base requests | New requests | Base bytes | New bytes |
| --- | ---: | ---: | ---: | ---: |
| Decoded IDs | 3 | 1 | 112 | 64 |
| Encoded payload | 1 | 1 | 9 | 9 |
| Output with tag and length | 1 | 1 | 11 | 11 |
| Total | 5 | 3 | 132 | 84 |

The [decoder](../../../src/packed.rs) checks the first and last
eight bytes of an 8–15 byte packed `int32` payload. The windows
overlap, so a continuation bit anywhere sends the whole run through
the normal decoder. That preserves truncation and overflow errors,
including the valid prefix before a failure. Shorter runs, caller
storage, other codecs and the bulk path for 16 bytes or more keep
their existing behavior.

**Why reserve 16 slots for nine values?** The old loop pushed values
individually and grew the vector to 4, 8 and then 16 slots. Starting
with 16 leaves the same room for edits. Starting with exactly nine
could grow to 18 on a second run of nine and 36 on the next push.
That would request 63 slots in all, more than the original 60.
The [regression tests](../../../tests/repeated_storage.rs) check that
split, a 15-ID batch with one edit, caller storage, every continuation
position in 7–17 bytes and both generated input paths.

## How does it compare with Prost?

**Parsing and summing nine short IDs took about the same CPU time as
Prost.** Forwarding the full message with nine short IDs reached
1.14–1.15× Prost. The field alone still trailed on forwarding. A
first write of that field took more than twice the CPU time of Prost.

Each ratio divides the CPU time of the base or Prost 0.14.4 by that
of the new pbrs build. Above 1 favors the new build. Pairs are logical
CPUs 4 and 2 on one host. The repeat column gives the range across
both CPUs and both links of each build. Unless indicated, the input
uses shared bytes and contains just the packed field with nine copies
of `127`. The full message adds strings, metadata, a map and bytes.

| Operation | Base / new | Prost / new | Base / new on repeat |
| --- | --- | --- | --- |
| First write | 1.206 / 1.237 | 0.455 / 0.441 | 1.230–1.276 |
| Parse and sum | 1.547 / 1.555 | 1.001 / 1.004 | 1.470–1.599 |
| Parse and forward | 1.409 / 1.372 | 0.982 / 0.969 | 1.362–1.438 |
| Parse, sum, append 99 and write | 1.335 / 1.350 | 0.884 / 0.907 | 1.312–1.384 |
| First write, borrowed input | 1.195 / 1.205 | 0.428 / 0.411 | 1.198–1.227 |
| Full message, first write | 1.159 / 1.072 | 0.801 / 0.773 | 1.001–1.161 |
| Full message, parse and forward | 1.156 / 1.136 | 1.142 / 1.153 | 1.128–1.160 |
| Full message, first write of 16 negative IDs | 0.963 / 0.996 | 0.607 / 0.588 | 0.939–0.972 |
| First write of 8 short IDs | 1.147 / 1.174 | 0.418 / 0.428 | 1.126–1.207 |
| First write of 15 short IDs | 1.249 / 1.240 | 0.626 / 0.585 | 1.224–1.288 |
| First write with a final 128 | 1.019 / 0.972 | 0.343 / 0.324 | 0.951–1.020 |
| First write of five two-byte IDs | 0.963 / 0.973 | 0.284 / 0.272 | 0.881–0.998 |
| First write of 16 short IDs | 1.061 / 1.058 | 0.645 / 0.642 | 0.961–1.013 |

**6 of 161 cases reached 3× Prost on both clocks and both CPUs** on
each revision. Five of the new build's six wins were repeated writes
of the same unmodified message. The sixth was forwarding 512 one-byte
IDs. None used the new short decoder. Across the same 161 cases,
consistent losses fell from 84 to 69. **31 of 35 first writes still
trailed** on both revisions. Run
`python3 -B docs/evidence/packed-short-read-20261214/operations.py`
for [counts by operation](operations.py).

This panel includes 39 cases beyond the previous comparison.
The 122 carried over had 50 consistent losses on the base and 46 on
the new build in this run. The results measure generated Rust code
on one host. Direct kernel, reflection and gRPC goals remain open.

## Where did latency get worse?

For the field alone, the first write had a lower median but a
**higher p99 on both CPUs**. Parse and forward improved at both
percentiles. For the full message with 16 negative IDs, the first
write got slower at both percentiles. Timer p50 / p99 was 20 / 40 ns
on both CPUs, with no recorded throttling.

| Operation, p50 / p99 in ns | Before, CPU 4 | After, CPU 4 | Before, CPU 2 | After, CPU 2 |
| --- | ---: | ---: | ---: | ---: |
| First write | 120 / 791 | 100 / 811 | 120 / 802 | 100 / 831 |
| Parse and sum | 170 / 371 | 120 / 211 | 161 / 371 | 120 / 210 |
| Parse and forward | 220 / 461 | 170 / 240 | 211 / 410 | 170 / 250 |
| Parse, sum, append 99 and write | 230 / 431 | 180 / 270 | 231 / 481 | 171 / 260 |
| Full message, first write | 151 / 1,022 | 130 / 902 | 151 / 1,052 | 130 / 942 |
| Full message, parse and forward | 521 / 731 | 451 / 591 | 521 / 781 | 451 / 641 |
| Full message, first write of 16 negative IDs | 251 / 1,683 | 270 / 1,723 | 251 / 1,802 | 270 / 1,823 |

## Did the work move to the encoder?

For the nine-ID field alone, total instructions on the first write
fell from 1,845 to 1,310 (29%). The [base](old/shareshortfirst9.svg)
and [new](new/shareshortfirst9.svg) profiles count 739 and 353
instructions inside `VarintI32::decode`. The encoder was unchanged
in source. Its inclusive count also moved, from 405 to 256. The
profiles include allocator work, so the total difference cannot
all be assigned to decoding instructions.

[Reading](new/shareshortread9.svg) took 42% fewer instructions than
the [base](old/shareshortread9.svg). [Forwarding](new/shareshortforward9.svg)
took 32% fewer than [before](old/shareshortforward9.svg). The full
message saved 11% when forwarding. Arrows below compare the base
and new pbrs builds. Counts include the complete operation.

| Operation | Requests | Requested bytes | Instructions | Prost requests / bytes / instructions |
| --- | ---: | ---: | ---: | ---: |
| First write | 5 → 3 | 132 → 84 | 1,845 → 1,310 | 1 / 11 / 714 |
| Parse and sum | 5 → 3 | 440 → 392 | 2,322 → 1,341 | 3 / 112 / 1,632 |
| Parse and forward | 7 → 5 | 460 → 412 | 3,042 → 2,061 | 4 / 123 / 2,288 |
| Parse, sum, append 99 and write | 7 → 5 | 462 → 414 | 3,192 → 2,211 | 4 / 124 / 2,422 |
| Full message, first write | 5 → 3 | 187 → 139 | 2,509 → 1,974 | 1 / 66 / 1,665 |
| Full message, parse and forward | 13 → 11 | 1,454 → 1,406 | 6,775 → 5,999 | 13 / 542 / 7,270 |
| First write of 8 short IDs | 4 → 3 | 66 → 50 | 1,636 → 1,329 | 1 / 10 / 671 |
| First write of 15 short IDs | 5 → 3 | 144 → 96 | 2,022 → 1,409 | 1 / 17 / 984 |

## Did the slower controls repeat?

A [longer comparison](followup.json.gz) used the same four binaries
for 24 blocks with twice the batch length of the ten-block repeat.
For the nine one-byte IDs, base / new CPU ratios ranged from 1.20 to
1.23 on the first write, 1.55 to 1.59 on parse and sum, and 1.40 to
1.44 on forwarding. The controls showed three remaining losses.

- `sharerearreadedit24` parses nine short IDs followed by 15 negative
  IDs, sums, appends 99 and writes. The primary and repeat CPU ratios
  were 0.934–0.977. With longer batches the range was 0.978–1.003,
  so the slowdown did not hold across all four comparisons.
- With ten short IDs before the negatives, `sharerearreadedit25`
  trailed the base across the four longer CPU comparisons, ranging
  from 0.937 to 0.993. The primary ratios were mixed at 0.961 and
  1.019.
- With 11 short IDs instead of nine, `sharerearreadedit26` stayed slower.
  Its longer comparison ranged from 0.949 to 0.969. The 161-byte payload
  takes the bulk path. This operation added one instruction and kept
  the same allocation counts. The timing difference remains unexplained.
- The first write of five two-byte IDs also trailed the base in both
  primary runs and on both links in the repeats. The longer comparison
  ranged from 0.962 to 0.998.

[Moving the allocation and conversion to a separate function](alternate.patch)
left the 26-ID edit slower at 0.948–0.968 and reduced the gain for
nine short IDs. The 24-ID edit fell to 0.921–0.945. We kept the
simpler implementation. The [alternative](alternate/followup.json.gz)
was only checked on the smaller panel. Replay both from the repository
root with the commands below.

```sh
study=docs/evidence/packed-short-read-20261214
python3 -B "$study/followup.py"
python3 -B "$study/followup.py" --alternate
```

## Recheck the work limits

These commands compare [base](old/work.json.gz) and
[new](new/work.json.gz) counts. The [dev-loop rule](../../../bench/devloop/src/main.rs)
requires at least 2% fewer instructions or allocation requests on
the target. Roll back the change if any pbrs case adds over 1% in
instructions, requests or requested bytes, or if decoded values,
canonical bytes or error behavior change.

```sh
study=docs/evidence/packed-short-read-20261214
python3 -B "$study/short.py" report --work
python3 -B "$study/short.py" controls report --work
python3 -B "$study/short.py" original report --work
```

In 24 of 161 comparisons and 24 of 254 [boundary
controls](controls/new/work.json.gz), instructions and requests
both fell by at least 2%. The sets overlap. The largest instruction
increase was 0.60% on the first write of one negative ID. No case
requested more bytes or made more allocation calls, including the
[four original cases](original/new/work.json.gz).

## Next experiment

**Try a two-byte ID at the end of the run.** For IDs 1 through 8
followed by 128, the first write still requests 148 bytes in six
calls. Prost requests 12 bytes once. Run
`python3 -B docs/evidence/packed-short-read-20261214/short.py report sharelatefirst9`.
Separate the growth of the decoded IDs from growth of the encoded
bytes. Compare that input with all one-byte IDs, five two-byte
IDs and a final truncated value before changing the decoder. Keep
the edit, split and negative-ID tests. Repeat `sharerearreadedit26`
on the same binary and a second link. Compare CPU and per-call tails
before attributing the slowdown to code layout. A sum with parsing
outside the timer is still missing.

## Rebuild the comparison

Use a clean scratch directory on Linux with dependencies cached and
both revisions available. This run used Rust 1.100.0, Python 3.12,
protoc 35.1 and Valgrind 3.24.0 on one AMD EPYC 9V74. Replace 4 and 2
with two logical CPUs available to your process. Start at the
repository root.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-short-read-20261214"
(
    cd "$(mktemp -d)"
    for build in old new; do
        bash "$study/build.sh" "$build" 1a92258eba9aba39078d343044a2596010f3db76
        bash "$study/profile.sh" "$build"
    done
    python3 -B "$study/short.py" controls report --results controls --work
    python3 -B "$study/short.py" report --results . --work
    (
        cd original
        python3 -B "$study/short.py" original report --results . --work
        python3 -B "$study/short.py" original collect --cpus 4 2
        python3 -B "$study/short.py" original recheck --cpus 4 2
    )
    python3 -B "$study/short.py" collect --cpus 4 2
    python3 -B "$study/short.py" recheck --cpus 4 2
    python3 -B "$study/short.py" report --results . shareshortfirst9
    mkdir followup
    cd followup
    ln -s ../old old
    ln -s ../new new
    python3 -B "$study/followup.py" --cpus 4 2
)
```

The [builder](build.sh) holds the generated schema, compiler,
`Cargo.lock` and consumer fixed across builds. Only `src/packed.rs`
changes. The [consumer](../packed-byte-sibling-20261214/consumer.rs)
gives both libraries identical input and checks values, bytes,
a clone and an edit. Both writers return fresh, owned output. A
[first write](../packed-forwarding-20261214/writes.rs.inc) uses
a different pre-parsed message each time. A read parses and sums all
IDs. The edit also appends 99 and writes. Forwarding parses and
writes without asking for the IDs.

Each [primary](paired.json.gz) and [longer](long.json.gz) comparison
used 16 randomized paired blocks. CPU 2 ran four times as many
iterations per block. Ratios use the median of paired ratios and
the faster of two linked Prost controls per block and clock. Each
p50 and p99 uses 1,024 individual samples. The [repeat](recheck.json.gz)
used ten blocks per CPU with two links of each pbrs build.
[Instructions](profile.sh) use the difference between 1,000 and
500 Callgrind iterations. The separate allocation build includes
reallocations. Requested bytes are cumulative, so they can exceed
peak memory.

To test the alternative, apply `alternate.patch` with
`git apply --unidiff-zero` in a scratch checkout of the base. Use
`git write-tree` after staging `src/packed.rs` and pass that tree ID
in place of the candidate commit when repeating the build.

## Check correctness

Run from a clean checkout with the [pinned Google tools](../../../vendor/google/PIN)
and Python protobuf 7.35.1 using upb.

```sh
cargo test --locked -p pbrs --test repeated_storage packed_
cargo test --locked -p pbrs --lib packed_decode
bash docs/evidence/packed-short-read-20261214/peers.sh
```

The [comparison](peers.sh) adds [80 inputs](short.py.inc) to
[the earlier check](../packed-decode-capacity-20261214/README.md#compatibility-checks).
All 952 upb rows matched, including 73 expected rejections. C++
`protoc` checked a subset of 336. The generated test covers borrowed
and shared input, canonical bytes, cloning and editing.

The [runtime checks](../packed-int32-write-20261214/README.md#runtime-checks)
matched 13 bundled bindings. [Google conformance](conformance.json)
passed three times with 5,631 binary and JSON cases and 909 text
cases each, with zero skips. The runner covers through Edition 2023.
[Edition 2024](../../edition-2024.md) remains separate.

The shared Rust runner passed 248 tests in 19 upstream suites and
one local suite, with seven documented exclusions. The focused Rust
tests passed on 1.100.0 (394) and 1.85.0 (345). All 26 storage tests
without default features and all 13 compatibility tests passed,
including the isolated offline consumer. Cargo Deny, Clippy, rustdoc
and the embedded `alloc-only` compile check passed. This run excludes
embedded execution, Miri, fuzzing, human guide testing and release
qualification.
