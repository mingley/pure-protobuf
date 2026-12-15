# JSON object reads with one map lookup per key

**Decoding 16 known fields took 3.1–9.0% fewer instructions.**
Key order mattered. With one known key and 16 ignored keys, pbrs still made
56 allocation requests to prost-reflect’s 18.

Dev-loop · Dec 15, 2026 · [Base `1d232a6`](https://github.com/mingley/pure-protobuf/commit/1d232a6ef5681e4348efe374b1653f8c8c9a7490) · [Trial `fffe90c`](https://github.com/mingley/pure-protobuf/commit/fffe90cc8bc5493553e586dee23199e26c0ccf29) · [Final `59acf04`](https://github.com/mingley/pure-protobuf/commit/59acf04910ae37b75d967bcca1d5762a89a994ed) · prost-reflect 0.16.5

## Complete dynamic reads

[The parser](../../../src/json.rs) used to search once to reject duplicate
keys and again to insert each new key after the first. The return value of
`insert` tells us whether a key already existed. A duplicate discards the
whole object, including when the old value was JSON `null`. We expected the
biggest savings when keys arrived in ascending order.

All rows start with a JSON string and a warm pool and end with a fresh
owned message that is dropped inside the measurement. The first two
groups decode the same `SimpleRequest` with `response_size = 7`. The
remaining groups read 16 known Google test fields in two orders.
Times are in nanoseconds per read.

| Input | Reader | CPU | p50 | p99 | Instructions | Requests | Bytes requested |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One key | Before | 282–376 | 270–271 | 366–411 | 3,419 | 6 | 1,389 |
| One key | After | 286–319 | 270–271 | 310–496 | 3,416 | 6 | 1,389 |
| One key | prost-reflect | 172–224 | 170 | 181–200 | 1,959 | 2 | 684 |
| One known, 16 ignored | Before | 4,382–5,477 | 3,681–3,726 | 6,896–13,850 | 54,419 | 56 | 3,165 |
| One known, 16 ignored | After | 4,069–5,191 | 3,445–3,486 | 5,728–23,570 | 49,184 | 56 | 3,165 |
| One known, 16 ignored | prost-reflect | 1,546–1,763 | 1,242–1,247 | 1,432–2,093 | 18,153–18,253 | 18 | 828 |
| 16 known, ascending | Before | 4,810–5,475 | 3,721–3,761 | 7,271–49,439 | 53,093 | 57 | 4,838 |
| 16 known, ascending | After | 3,997–4,353 | 3,525–3,566 | 5,684–8,217 | 48,302 | 57 | 4,838 |
| 16 known, ascending | prost-reflect | 2,892–3,362 | 2,538–2,559 | 3,486–4,942 | 28,538–28,601 | 19 | 2,303 |
| 16 known, descending | Before | 4,197–5,033 | 3,656–3,705 | 7,216–22,168 | 47,718 | 57 | 4,838 |
| 16 known, descending | After | 4,289–4,551 | 3,676–3,716 | 7,101–18,638 | 46,219 | 57 | 4,838 |
| 16 known, descending | prost-reflect | 2,948–3,541 | 2,574–2,594 | 3,625–5,889 | 28,477–28,540 | 19 | 2,303 |

For one known and 16 ignored keys, p50 fell 5.3–7.5%. The p99 change
ranged from 46% lower to 222% higher. For 16 known fields in ascending
order, CPU fell 11–22% in all four pairs. In descending order CPU ranged
from 11% lower to 5% higher. Compare paired measurements in the CSV.

**prost-reflect had lower CPU, p50 and p99 in all 108 matched summaries**
(27 successful inputs × two builds × two placements). The readers handle
duplicates differently. This is a comparison of the public APIs on these
inputs. It cannot establish a general performance ratio for identical validation.

## Duplicate keys and aliases

The [first trial](trial.json.gz) rejected an input with both
`optional_nested_message` and `optionalNestedMessage` more slowly at p50.
In [24 more blocks per CPU](trial-paired.json.gz), p50 rose 2.4–3.3%.
It rose more than 1% in 39 of 48 pairs. A second run of the unchanged
baseline had a median difference of zero on both CPUs.

The duplicate-field path formatted an error that [`ParseError`](../../../src/error.rs)
immediately discarded. [Returning the same public error directly](alias.json.gz)
in [`0763b1e`](https://github.com/mingley/pure-protobuf/commit/0763b1e9b0028a1f30428b34acd050a94435bf21)
saved two requests and 126 requested bytes on that input. Literal duplicates
still took longer, so the final reader checks the value returned by `insert`
and avoids formatting discarded field names on rejection.

On the final build, p50 for the first alias order fell 9.8–11.5% and
for the reverse order fell 5.2–9.5%. For the same key repeated literally,
p50 fell 4.6–8.5%. Each strict unknown-field rejection saved one request.
These are rejection costs. They do not count toward successful reads.

## What the counters show

* **A10, JSON parsing.** On the 17-key request, parsing alone went from
  33,129 to 27,946 instructions. Over 256 full reads, the
  [before](before.svg) and [after](after.svg) profiles show
  `parse_json_no_dup` dropping from 7.08 to 5.76 million instructions.
  `field_by_name` stayed at 5.06 million.
* **A12, reflection.** Both builds passed the 2% instruction target on
  parse and complete reads for 8 and 16 keys, in both orders, with known
  or ignored fields, and for the 17-key input. All seven isolated lookup
  controls and 80 JSON operations stayed inside the 1% instruction and
  allocation guard. No instruction or allocation count increased.
* **A13, allocations.** The number and size of allocations on successful
  reads stayed the same. For one known field, the JSON tree took
  four requests and a complete read took six. Measure whether the set
  that tracks duplicate field numbers can stay empty until needed.

### Timing losses

On the shared host, CPU for Google’s `optionalInt32` read rose 1.8–17.5%
and p50 with one ignored key rose 2.0–2.3% across the four pairs.
[Eight more blocks per CPU](recheck.json.gz) rotated the input order and
alternated the binaries. Neither loss repeated on both CPUs. The
one-ignored-key p50 moved by −0.1% and +1.1%. There were no throttled
periods in the timing windows.

A [separate check with 24 pairs per CPU](paired.json.gz) ran the base a
second time in every block to estimate timing variation. The first duplicate
alias case no longer exceeded the base p50 by over 1% in any of 48 pairs.
Two parser-only losses remain in this check. CPU for the conflicting
spellings rose 3.7–9.8%, and `optionalInt32` p99 rose 6.1–7.5%.
Running the baseline against itself gave +2.8–3.5% and 0%, respectively.
Keep both inputs as controls. The smaller instruction counts do not
guarantee lower latency.

## Check the results

Run these commands from the repository root with Python 3.10 or later.
The [first capture](data.json.gz) and [rebuild](repeat.json.gz) each
include two CPU placements. The CSV lists 402 rows per build, including
failures, parsing, lookups, CPU, wall time, p50, p99, simulated instructions
and requested allocations and bytes.

```sh
d=docs/evidence/reflection-json-entry
python3 -B "$d/results.py"
python3 -B "$d/results.py" --repeat
python3 -B "$d/results.py" --trial
python3 -B "$d/results.py" --alias
python3 -B "$d/results.py" --csv
python3 -B "$d/results.py" --repeat --csv
python3 -B "$d/recheck.py"
python3 -B "$d/paired.py" --trial
python3 -B "$d/paired.py"
python3 -B "$d/test_results.py"
```

The [unchanged baseline](baseline.json.gz) first reproduced all 63 native
counter rows from [the previous experiment](../reflection-json-names/README.md).
[The same consumer](../reflection-json-names/json.rs) then read 40 inputs.
Twelve [additional cases](controls.txt) use 2, 8 or 16 distinct keys in
ascending and descending order. [The generator](controls.py) uses protoc
to check the expected wire bytes for known fields. For ignored fields the
decoded `response_size` must equal 7. Of 40 inputs, 27 returned identical
owned messages. Three shared errors and ten [different outcomes](../reflection-json-names/README.md#which-inputs-agree)
have no peer timings. Duplicate validation differs between libraries.

[Rebuild](build.sh) on Linux with Rust 1.100.0, protoc 35.1, Valgrind 3.24,
`taskset`, logical CPUs 3 and 4 and both Git revisions. The commands below
use a fresh directory. Append `--trial` or `--alias` to the build command
to measure the first or second candidate. The timing checks use the
binaries in the scratch directory. The first compares that capture with
the archived first build.

```sh
work=$(mktemp -d)
bash "$d/build.sh" "$work/study"
python3 -B "$d/recheck.py" --capture "$work/study"
python3 -B "$d/paired.py" --capture "$work/study"
```

CPU and wall time use 16,384 reads per block. Each p50 and p99 comes
from 2,048 additional individual samples. All six reader orders ran once
per placement with alternating input order on logical CPUs 3 and 4 of
a shared AMD EPYC 9V74 host with a four-CPU quota. Values are medians of those
six blocks, then ranges across both builds and placements. A separate
Callgrind run and a separate allocator build each measured 256 operations.
[Full methodology and lookup controls](../reflection-json-names/README.md#reproduce).

## Compatibility and rollback

[Google v35.1](conformance.json) passed 5,631 binary and JSON cases plus
909 text cases in each of three runs through Edition 2023, with zero
skips. [Local tests](../../../tests/json_nested_descriptors.rs) also cover
escaped duplicates inside ignored arrays, duplicate aliases in both orders,
numbers above `u64::MAX` and a later literal number marker. All 40 outcomes
matched in a separate consumer with serde_json’s `preserve_order` enabled.
To check this feature combination in the new scratch directory, run the
following commands after the rebuild.

```sh
(
  cd "$work/study"
  cp -R probe order-probe
  sed -i 's/^serde_json = "=1.0.157"$/serde_json = { version = "=1.0.157", features = ["preserve_order"] }/' order-probe/Cargo.toml
  cargo run --manifest-path order-probe/Cargo.toml --features native --bin json-names -- check forward > order.check
  cmp after/clocked.check order.check
)
```

From the repository root, repeat the runtime checks with the pinned
Google source and test runner available.

```sh
cargo test --locked -p pbrs --lib --test dynamic --test dynamic_required_merge --test differential_formats --test generated_oneof --test generated_scalars --test generated_wkt --test generated_json --test generated_text --test json_text_ext --test json_nested_descriptors --test conformance_json_output
cargo test --locked -p pbrs --no-default-features --features json --lib --test dynamic --test dynamic_required_merge --test json_nested_descriptors
cargo +1.85.0 test --locked -p pbrs --no-default-features --features json --lib --test dynamic --test dynamic_required_merge --test json_nested_descriptors
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
./scripts/conformance.sh
python3 -B docs/evidence/reflection-json-names/google.py
```

Revert the affected runtime change if a checked output changes or the
counter guard fails on a matched rebuild. This touches no unsafe code,
generated source, transport or shipping dependency.
