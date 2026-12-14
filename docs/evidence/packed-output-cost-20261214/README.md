# Where does the second write spend time?

For a complete message that has already been serialized, **start with
the writer**. The generated size lookup was at least 5.24× as fast as
Prost's on both full messages. A checked write into a warm vector
reached 2.39–2.91×. Neither library allocated on that path. Adding one
`headers` entry cost pbrs another 165 instructions per checked write,
with no change in the work to return the cached size.

**PK-04bc · December 14, 2026 · local dev-loop.** The comparison uses
the [same generated bindings as PK-04bb](../packed-repeat-int32-20261214/README.md)
at [`e149ba3`](https://github.com/mingley/pure-protobuf/commit/e149ba3d84318c38626c8dc6f9aef7669f4a2a7d)
and Prost 0.14.4. The runtime source also matches `bb8b380`. Input
parsing, initial serialization and final message destruction are outside
the measured operation. For application code see
[when to reuse the output vector](../../benchmarks.md#reuse-the-output-vector).

## Check an operation

From the repository root, the first command checks all saved samples.
The second prints per-build CPU, elapsed time, p50, p99, work and
allocations for two specific cases. Use any case name from the first
report to inspect another operation.

```sh
study=docs/evidence/packed-output-cost-20261214
python3 -B "$study/stages.py"
python3 -B "$study/stages.py" sharelatefullreuse9 sharelatefullnomapreuse9
```

Each row compares **Prost time divided by pbrs time** for the same
input ownership and result. The ranges span four logical CPUs and
two links of the same source. The timings use the faster of the
two Prost controls in each paired block.

| Input | Operation | CPU ratio | Elapsed ratio | Allocations per call, both libraries |
| --- | --- | ---: | ---: | ---: |
| Shared, five copies of 300 | Fresh vector | 2.000–2.040 | 2.007–2.058 | 1 × 12 B |
| Shared, five copies of 300 | Clear and encode | 2.444–2.540 | 2.538–2.564 | 0 |
| Shared, five copies of 300 | Cached size | 2.136–2.343 | 2.294–2.390 | 0 |
| Full shared, nine IDs | Fresh vector | 2.402–2.520 | 2.411–2.563 | 1 × 67 B |
| Full shared, nine IDs | Clear and encode | 2.386–2.607 | 2.402–2.645 | 0 |
| Full shared, nine IDs | Cached size | 5.244–6.924 | 6.721–7.606 | 0 |
| Full borrowed, sixteen IDs | Fresh vector | 2.366–2.758 | 2.371–2.799 | 1 × 73 B |
| Full borrowed, sixteen IDs | Clear and encode | 2.533–2.862 | 2.520–2.907 | 0 |
| Full borrowed, sixteen IDs | Cached size | 6.045–7.720 | 7.859–8.459 | 0 |

`again` measures `serialize()` and `encode_to_vec()` including dropping
the returned vector. `reuse` clears a caller-owned vector with enough
capacity and calls each library's `encode`. `size` compares
`serialized_len()` with `encoded_len()` on messages already written once.
Only pbrs caches the total in these bindings. `raw` compares `write_to`
with `encode_raw` to locate work inside the writer. It skips the public
encode checks. The separately timed operations cannot be added or
subtracted to estimate a saving.

## What changes when we add a header?

Both complete inputs carry an ID, method, path, user, nested metadata,
packed IDs, a tag and three extra bytes. The shared input has IDs
1 through 8 then 128. The borrowed one has IDs 1 through 16. Compare
each with its own `nomap` control. The only change is a single entry
`"key" → "value"`, which adds 14 bytes to the wire.

| Checked write | pbrs instructions, without → with | Prost instructions, without → with | pbrs time with / without | Prost time with / without |
| --- | ---: | ---: | ---: | ---: |
| Shared | 502 → 667 | 1,310 → 1,574 | 1.356–1.529 | 1.222–1.239 |
| Borrowed | 535 → 700 | 1,620 → 1,884 | 1.455–1.674 | 1.172–1.223 |

The [cached size](old/sharelatefullsize9.svg) costs 31 instructions
including the measurement loop. Adding the entry also raises the
raw writer's instruction count by 165 on each input. Compare [with](old/sharelatefullreuse9.svg)
and [without](old/sharelatefullnomapreuse9.svg) the entry. The generated
[map writer](../../../src/codegen/encode.rs) still needs the embedded
length, the tags and the bytes of both strings. This comparison includes
all of that work and the extra output. It does not isolate one branch.
The [five wider IDs](old/sharewidereuse5.svg) are a separate field-only
case without any headers.

## Timing variation and tail checks

For fresh output, the ratio between pbrs links ranged from 0.979 to
1.025 on the two complete messages. On the five wider IDs it was
0.999–1.007. With reused output the full borrowed control **without**
the entry reached 1.146 between links despite identical instruction and
allocation counts. Timing can vary even at fixed source. These runs
cannot establish the cause of [earlier repeat-write losses](../packed-repeat-int32-20261214/README.md#why-the-runtime-stayed-the-same).

The short diagnostics in `stages.py` have 1,024 individual samples per
case and link. For a larger sample use the [separate capture](tails.json.gz)
with `python3 -B "$study/tails.py"`. It kept 10,240 exact nanosecond
observations per library, case and link on CPU 4 in ten randomized blocks.
The table shows p50/p99 in nanoseconds. The empty operation took 20/31 ns.
The reported times include timer overhead. These small values are sensitive to timer
overhead and host scheduling. They do not establish a production tail ratio.

| Clear and encode | pbrs A | pbrs B | Prost A | Prost B |
| --- | ---: | ---: | ---: | ---: |
| Shared, five copies of 300 | 30/31 | 30/31 | 40/51 | 40/51 |
| Full shared, nine IDs | 60/90 | 60/90 | 130/160 | 130/170 |
| Full borrowed, sixteen IDs | 60/100 | 60/91 | 150/181 | 150/221 |

## Why the generator stayed unchanged

When the entry length fits in one byte, so do the string lengths inside
it. We tried emitting those lengths directly. The [first trial](trials/inline.patch)
kept the general encoding in the loop. The [second](trials/outlined.patch)
moved the fallback into a separate function. Both passed the map-length
test. Both increased work beyond the [1% regression limit](../../plan/world-class/README.md#scoreboard)
on messages without headers.

| Checked write into a warm vector | Original instructions | Inline fallback | Separate fallback |
| --- | ---: | ---: | ---: |
| Full shared | 667 | 651 | 653 |
| Same shared message without headers | 502 | 510 | 513 |
| Full borrowed | 700 | 678 | 679 |
| Same borrowed message without headers | 535 | 537 | 539 |
| Shared, five copies of 300 | 157 | 160 | 159 |

Run `python3 -B "$study/trials.py"` to compare both links across all
20 cases. Allocation counts, requested bytes and Prost work stayed the
same. The trials stopped at this check. They have no speedup claim or
full conformance result.

**Next experiment.** Move the entire string-map writer out of the
generated message body. First check instruction counts and code size
for absent maps and for one, four and sixteen entries. Include short
and long values. Keep the two link controls and repeat the public timing
cases only if the work checks pass. The [map-length regression test](../../../tests/proof/codec_benchmark/README.md#check-a-map-edit-against-prost)
at `32ed449` checks edits across 127 and 16,383 bytes in both directions
against Prost. It uses the schema's ordinary `Rpc` with int64 IDs.
The timing consumer generates `Rpc32` with int32 IDs. The map field is
the same in both.

## Reproduce locally

Use Linux, Rust 1.100.0, `protoc` 35.1, Valgrind 3.24.0, Python 3 and
GNU sed. The measurements ran on an AMD EPYC 9V74 virtual machine with
four logical CPUs selected from the allowed set. Substitute four distinct
available IDs below. Start in the repository root with `e149ba3` in Git
history. Build in a new directory so the scripts only patch a disposable
copy of the generated consumer.

```bash
set -e
study="$PWD/docs/evidence/packed-output-cost-20261214"
work=$(mktemp -d)
(
    cd "$work"
    bash "$study/../packed-repeat-int32-20261214/build.sh" old
    bash "$study/build.sh"
    cd stages
    for link in old new; do
        (cd "$link" && python3 -B "$study/stages.py" collect --profile)
    done
    (cd old && bash "$study/stacks.sh")
    python3 -B "$study/stages.py" collect --cpus 4 2
    mkdir extra
    (
        cd extra
        ln -s ../old ../new ../field.time ../field.alloc .
        python3 -B "$study/stages.py" collect --cpus 1 3
    )
    python3 -B "$study/tails.py" --collect 4
    python3 -B "$study/stages.py" --results .
    python3 -B "$study/tails.py" --results .
)
```

The [consumer](stages.rs.inc) compares output to a canonical Prost
message before measurement. Both parsers receive the same shared
`Bytes` or borrowed slice. Each measured call uses its own prepared
message. The two links (`old` and `new`) have separate binary hashes
but identical source. The [collector](../packed-field-group-20261214/collect.py)
uses 16 randomized blocks and reverses order within block pairs. The
runs on [CPU 4](paired.json.gz) and [CPU 1](extra/paired.json.gz) use
2,048 operations per block. [CPU 2](long.json.gz) and [CPU 3](extra/long.json.gz)
use 8,192. All four reported zero CPU throttle events.
[Callgrind](old/work.json.gz) counts instructions in `packed_window`
using the difference between 1,000 and 500 iterations. A separate
allocation build counts requests and requested bytes. Both matched
across the [second link](new/work.json.gz).

To rebuild a [trial](trials.py), use another temporary directory.
After the first build command and before `bash "$study/build.sh"`,
run `(cd src && git apply "$study/trials/inline.patch")` or substitute
`outlined.patch`. Stop after both `--profile` calls to repeat the
instruction and allocation checks. To run the [boundary test](../../../tests/proof/codec_benchmark/tests/output.rs)
against that generator, copy it into the temporary
`src/tests/proof/codec_benchmark/tests/` and run
`cargo test --locked --manifest-path src/tests/proof/codec_benchmark/Cargo.toml --test output`.
