# What do unknown fields cost in dynamic JSON?

Ignoring 16 unknown keys took **28–38% less CPU** after the
[field lookup change](../reflection-name-misses/README.md). Reading only
the known key took **4–17% more CPU** in the same mode. **prost-reflect
used less CPU in all 60 comparisons** with identical successful outputs.

Dev-loop · Dec 15, 2026 · [Before `c4f80cc`](https://github.com/mingley/pure-protobuf/commit/c4f80cc23d9b12bcce4544ee972e0626a6f03dcd) · [After `0af1564`](https://github.com/mingley/pure-protobuf/commit/0af156406729f703afc5d541c2cd1cacb7b5968b) · [Consumer `65c9174`](https://github.com/mingley/pure-protobuf/commit/65c9174a0d74818b05c407c21d8eb91e4a1452f1) · prost-reflect 0.16.5

## Complete reads

Each call decodes a fresh `grpc.testing.SimpleRequest` from a string and
drops the owned message. Every row below returns `response_size = 7`
(wire `10 07`). Both libraries ignore unknown fields. Ranges span two
clean builds on each of two CPU placements. Compare within each pair.

| Extra keys | Reader | CPU ns | p50 ns | p99 ns | Instructions | Requests | Bytes requested |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | pbrs before | 301–317 | 270–271 | 321–406 | 3,436 | 6 | 1,389 |
| 0 | pbrs after | 314–364 | 271–280 | 356–416 | 3,419 | 6 | 1,389 |
| 0 | prost-reflect | 171–196 | 170 | 186–221 | 1,963 | 2 | 684 |
| 1 | pbrs before | 620–670 | 561–571 | 661–991 | 7,897 | 11 | 1,427 |
| 1 | pbrs after | 526–610 | 451–460 | 596–721 | 5,889 | 9 | 1,413 |
| 1 | prost-reflect | 242–285 | 231 | 310–361 | 2,949–2,974 | 3 | 691 |
| 16 | pbrs before | 6,486–7,485 | 5,469–5,509 | 21,337–54,321 | 85,116 | 88 | 3,453 |
| 16 | pbrs after | 4,375–5,156 | 3,741–3,751 | 13,190–16,490 | 54,394 | 56 | 3,165 |
| 16 | prost-reflect | 1,435–1,862 | 1,242–1,277 | 1,908–2,158 | 18,182–18,307 | 18 | 828 |

Across all 15 shared successes, prost-reflect had lower p50 in 60/60
paired summaries and lower p99 in 59/60. The exception was `response_size`
in the first build on CPU 4 (336 ns for pbrs, 365.5 ns for prost-reflect).
The libraries enforce different duplicate policies. These timings describe
their public APIs on the [specified inputs](cases.txt). They cannot establish
a general speed ratio at equivalent validation strength.

## Which inputs agree?

The [consumer](json.rs) checks the serialized output or error before timing.
All 28 pbrs outcomes matched across revisions. Three shared rejections and
ten disagreements have no peer speed ratio.

| Input | pbrs | prost-reflect |
| --- | --- | --- |
| Known names, including declared `FIELD_NAME11` and its JSON spelling `FIELDNAME11` | Same bytes | Same bytes |
| One, 16 or nested unknown keys, strict | Parse error | Unrecognized field |
| `RESPONSE_SIZE`, `some.response_size` or `some.RESPONSE_SIZE`, strict | Keeps 7 | Unrecognized field |
| First two of those, ignoring unknowns | Keeps 7 | Empty message |
| Both spellings of the size field, either order | Parse error | Keeps the last value, 8 |
| Repeated child key or both child spellings, either order | Parse error | Keeps the last, empty child |

The [pinned Google runner](google.txt) checked the escaped field name,
ignored number and object, and the three duplicate child cases against the
pbrs conformance binary. [The check](google.py) matches payloads, preserves
duplicate order and verifies wire bytes or rejection. The dotted and
arbitrary uppercase cases check local behavior. They carry no Google
requirement here. The other library has no separate duplicate rejection
option in the pinned deserializer.

## Where the time goes

* **Parsing.** For 16 extra keys, `pbrs::json::parse` alone used 54
  requests, 2,437 bytes and 33,148 instructions. The full read used 56
  requests. The [after profile](after.svg) attributes 7.09 million of
  13.92 million instructions to `parse_json_no_dup` over 256 calls.
  [Before](before.svg), field lookup accounted for 12.89 million.
  It now accounts for 5.05 million. The [peer](peer.svg) can consume
  ignored values without materializing a JSON tree.
* **Name resolution.** Across 199 descriptors in the full Google bundle,
  `__unknown__` fell from 79–89 to 33–41 ns CPU with zero requests after
  the change. Alias CPU moved between −10% and +10%, JSON names between
  −12% and +7%. Both used fewer instructions. On complete uppercase
  `RESPONSE_SIZE` reads, CPU varied from −17% to +8% and p99 rose on
  all four pairs. The known nested control also took 2–37% more CPU.
* **Rejection.** With 16 unknown keys, strict pbrs reads still parsed
  the entire JSON object. Stopping at the first unresolved name saved
  only two requests relative to the previous strict reader, from 59 to 57.
  CPU changes ranged from −3% to +8%.

Next, measure a single map entry lookup in
[`JsonNoDupVisitor::visit_map`](../../../src/json.rs) where every key
after the first currently uses `contains_key` and then `insert`. Preserve
duplicate rejection at all depths. Require a repeatable improvement of at
least 2% in instructions or allocations on the target and no primary
regression over 1% before landing a runtime change. This study changes no
runtime code.

## Reproduce

From the repository root with Python 3.10 or newer, replay either capture
or export all 282 rows per build. The CSV separates complete reads, JSON
parsing and lookups. Each row includes CPU, p50, p99, instructions, allocator
requests and bytes.

```sh
d=docs/evidence/reflection-json-names
python3 -B "$d/results.py"
python3 -B "$d/results.py" --repeat
python3 -B "$d/results.py" --csv
python3 -B "$d/results.py" --repeat --csv
python3 -B "$d/test_results.py"
```

To recapture, use a Linux checkout with both source revisions, Rust
1.100.0, Valgrind 3.24, `taskset` and CPUs 3 and 4 available. Run the
first command again with a new scratch path for the second build. The
last two commands use the pinned Google v35.1 tools and conformance binary
built by [the conformance script](../../../scripts/conformance.sh).

```sh
bash "$d/build.sh" "$(mktemp -d)/study"
cargo build --locked --release --bin conformance
python3 -B "$d/google.py"
```

[Build](build.sh) isolates Cargo features. Only pbrs enables serde_json
1.0.157 arbitrary precision. Both use warmed pools, the same input bytes
and a full end-of-input check. pbrs calls `DynamicMessage::from_json_with_pool`.
The peer calls `deserialize_with_options` and `end`. Neither includes
descriptor load or output serialization. Both load the first nine complete
Google records for paired reads because
[the peer cannot load the full bundle](../reflection-field-maps/README.md#first-load-drop-and-reload).

[Capture](capture.py) runs all six reader orders per placement with
alternating case order. Each block measures process CPU and wall time for
16,384 reads after 256 warmups, then samples 2,048 individual calls for tails.
[Lookup controls](../reflection-field-maps/index.rs) use 65,536 lookups and
4,096 samples. Values are medians across six blocks. Separate Callgrind
and allocator runs use 256 reads or 4,096 lookups. Instructions are simulated
Ir. All four timing series had zero throttled periods on the shared AMD EPYC
9V74 host with a four-CPU quota. The [first capture](data.json.gz) and
[rebuild](repeat.json.gz) include raw batches, counters, versions and hashes.
