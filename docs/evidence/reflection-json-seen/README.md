# One fewer allocation on single-field dynamic JSON reads

Decoding `{"responseSize":7}` took **five allocation requests, down from six**.
The nested `{"responseStatus":{"code":7}}` took eight, down from ten.
prost-reflect needed two and four respectively. It used less CPU and had
lower p50 in all 132 comparisons and lower p99 in 128.

Dev-loop · December 15, 2026 · [Base `d7ab46a`](https://github.com/mingley/pure-protobuf/commit/d7ab46afafe8914af38e2fdad2072658fa15873e) · [Trial `5f12389`](https://github.com/mingley/pure-protobuf/commit/5f12389edce48d9aaa6963eb56fd8bc1d0e31675) · [Final `e6a0045`](https://github.com/mingley/pure-protobuf/commit/e6a00458238cdb8c6df638000d3e35e50da0bd2a)

## Complete reads

Starting from a JSON string and a warm descriptor pool, each reader
constructs and drops a fresh owned message. Times are nanoseconds per
read. Ranges span two builds and two CPU placements.

| Input | Reader | CPU | p50 | p99 | Instructions | Requests | Bytes requested |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One integer | Base | 288–318 | 276–280 | 316–401 | 3,426 | 6 | 1,389 |
| One integer | Final | 270–282 | 260–266 | 300–416 | 3,221 | 5 | 1,333 |
| One integer | prost-reflect | 173–177 | 170 | 181–260 | 1,959 | 2 | 684 |
| Nested integer | Base | 475–526 | 440–451 | 521–691 | 5,597 | 10 | 2,755 |
| Nested integer | Final | 447–529 | 410 | 511–646 | 5,189 | 8 | 2,643 |
| Nested integer | prost-reflect | 321–344 | 300–301 | 321–451 | 3,583 | 4 | 1,362 |
| One known, 16 ignored | Base | 3,978–4,371 | 3,490–3,510 | 5,252–6,694 | 49,206 | 56 | 3,165 |
| One known, 16 ignored | Final | 3,923–4,127 | 3,455–3,510 | 5,448–7,400 | 49,077 | 55 | 3,109 |
| One known, 16 ignored | prost-reflect | 1,412–1,537 | 1,247–1,256 | 1,592–2,048 | 18,203–18,253 | 18 | 828 |

Both libraries returned the same bytes on 33 of 46 inputs. Timings
against prost-reflect 0.16.5 cover those 33 successful inputs on two builds
and two CPU placements. Three shared errors and [ten different outcomes](../reflection-json-names/README.md#which-inputs-agree)
have no peer timings. The libraries do different validation work.

On one integer, p50 fell 3.6–6.8% but the p99 change ranged from
4.9% lower to 19.9% higher. On the nested read, p50 fell 6.8–9.0% and
p99 fell 1.9–16.2%. These ranges compare paired runs on a shared host.

## Where the allocation went

A null field isolates duplicate tracking. The [pre-change measurement](baseline.json.gz)
of `{"responseSize":null}` counted two allocations for parsing and three
for a complete read, even though the value left no stored field. With
the new reader both paths use two allocations and request 644 bytes.
A numeric value adds storage for the decoded field.

We expected a single-field read to avoid allocating the set by holding
one number on the stack. [The reader](../../../src/json.rs) remembers the first field number
separately. A second distinct field still uses the ordered set. A name
and its alias still collide when the first value was null, an empty list
or an ignored enum. Ignored keys never take the first slot.

* **A10 and A12.** For one known field and 16 ignored keys, compare the
  [before](before.svg) and [after](after.svg) profiles over 256 reads.
  The set insert and drop calls disappear. `decode_message` falls from
  5,364,584 to 5,332,072 simulated instructions. Storing the field still
  takes 24,576 instructions in `insert_entry`.
* **A13.** All 19 successful one-key inputs with a resolved field saved
  at least 2% of allocation requests. In the wider controls, one known
  field plus 16 ignored keys went from 56 to 55 requests, a 1.8% saving.
  With 2, 8 or 16 known fields in either order the request count held
  steady. All 99 native operations on both placements stayed within the
  1% instruction and allocation limits. Only the two unknown-only inputs
  used more instructions, by at most 0.10%.

The next opportunity is the root JSON object. Parsing alone still costs
four allocations on a one-key integer read and 54 on the 17-key request.
[PK-16a](../../gap-audit.md#native-rust-bindings-reflection-and-code-generation)
tracks a streaming read that preserves duplicate checks inside ignored values.

## Timing checks

The [first trial](trial/data.json.gz) saved the 56-byte set allocation
but made a literal duplicate slower to reject. In [24 more blocks per
CPU](trial/paired.json.gz), median rejection time rose 2.3–2.6%. A second
run of the baseline in those blocks had zero median change. Rejection
happens before any field number is resolved.

Formatting a serde error allocated a string that [`ParseError`](../../../src/error.rs)
discarded. Returning the same public error directly took rejection from
13 requests to 10 and from 1,548 bytes to 1,422. Median
rejection time fell 22.3–23.2% in the main comparisons.
In the [paired recheck](paired.json.gz) p50 fell 23.2% on each CPU.
None of the 48 pairs exceeded the baseline by more than 1%.

No complete read exceeded a 1% regression for the same timing metric
across all four comparisons. Three **parser-only CPU** measurements did. We rotated
inputs for [eight additional blocks per CPU](recheck.json.gz).
The losses for `{}` and `FIELD_NAME11` did not repeat on both CPUs.
Parsing the 17-key request still cost 4.3–20.1% more CPU in the
`parse.reject-many` control.

In [24 further blocks per CPU](parser/paired.json.gz), `parse.reject-many`
and `parse.many` gave `json::parse` identical bytes. Their median paired
CPU changes ranged from +0.5% to +5.5%. Repeating the baseline against
itself gave −3.5% to +3.2%. The complete read that accepts unknown keys
used 4.3–5.4% less CPU in those blocks. Keep the independent parse as a
control for PK-16a. These data do not establish a general latency win.

## Reproduce the measurements

From the repository root, replay the saved data with Python 3.10 or later.
The CSV reports CPU, elapsed time, p50, p99, simulated instructions,
allocation requests and requested bytes for every case. Add `--trial` to
inspect the [first implementation](trial/) with `results.py`, `recheck.py`
or `timings.py`. The `--parser` follow-up covers only the final build.

```sh
d=docs/evidence/reflection-json-seen
python3 -B "$d/results.py"
python3 -B "$d/results.py" --repeat
python3 -B "$d/results.py" --csv
python3 -B "$d/results.py" --repeat --csv
python3 -B "$d/recheck.py"
python3 -B "$d/timings.py"
python3 -B "$d/timings.py" --parser
python3 -B "$d/test_results.py"
```

The [first build](data.json.gz) and [clean rebuild](repeat.json.gz) used
Linux, Rust 1.100.0, protoc 35.1, Valgrind 3.24 and `taskset` on logical CPUs
4 and 3 of a shared AMD EPYC 9V74 with a four-CPU quota. To build again,
fetch the two source revisions and use a fresh directory.

```sh
work=$(mktemp -d)
bash "$d/build.sh" "$work/study"
python3 -B "$d/recheck.py" --capture "$work/study"
python3 -B "$d/timings.py" --capture "$work/study"
python3 -B "$d/timings.py" --parser --capture "$work/study"
```

[The build](build.sh) uses the pinned [PK-18ae script](../reflection-json-entry/build.sh),
changes the source revisions, appends [six controls](controls.txt) and runs
the new counter checks. The [consumer](../reflection-json-names/json.rs)
uses separate dependency graphs for pbrs and prost-reflect. The six possible
orders of baseline, candidate and peer run once per CPU, alternating the
direction of the inputs. Each block times 16,384 reads for CPU and elapsed
time plus 2,048 individual samples for p50 and p99. Counter runs measure 256
operations separately. [Measurement details](../reflection-json-names/README.md#reproduce).

## Compatibility checks

The [regression tests](../../../tests/json_nested_descriptors.rs) cover
nulls, defaults, empty lists, ignored enum values, literal and escaped
duplicate keys, aliases before and after another resolved field, nested
maps, oneof conflicts, strict unknowns and malformed or trailing input.
Google’s message-set extensions numbered 1,547,769 and 4,135,312 remain
distinct. Bracketed and unbracketed spellings of either conflict.

The ordered consumer matched all 46 outputs and ran the same ten tests
as the default map. [Google v35.1](conformance.json) passed 5,631 binary and JSON cases and
909 text cases in each of three runs with zero skips through Edition 2023.
The pinned runner has no Edition 2024 cases. Repeat the [runtime checks](../reflection-json-entry/README.md#compatibility-and-rollback)
with the same Rust and Google pins.

The default JSON map sorts its keys. Check the opposite visitation orders
by enabling `serde_json/preserve_order` in the scratch consumer after
the rebuild above.

```sh
git archive e6a00458238cdb8c6df638000d3e35e50da0bd2a tests/json_nested_descriptors.rs tests/fixtures/json_nested_descriptors.fds |
    tar -x -C "$work/study/probe"
(
  cd "$work/study"
  cp -R probe ordered
  ln -s pbrs-0.2.4/vendor ordered/vendor
  sed -i -e 's/^serde_json = "=1.0.157"$/serde_json = { version = "=1.0.157", features = ["preserve_order"] }/' -e '/^\[features\]/a json = ["native"]' ordered/Cargo.toml
  cargo test --manifest-path ordered/Cargo.toml --features json --test json_nested_descriptors
  cargo run --locked --manifest-path ordered/Cargo.toml --features json --bin json-names -- check forward > ordered.check
  cmp after/clocked.check ordered.check
)
```

Revert the affected runtime commit if an expected outcome changes, a
single resolved field loses its allocation saving or any instruction or
allocation count exceeds the 1% regression limit on a matched rebuild.
