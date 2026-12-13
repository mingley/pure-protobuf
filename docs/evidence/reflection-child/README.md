# Does reusing the output buffer avoid allocations for nested messages?

**PK-18g · Rust reflection · local dev-loop study · December 13, 2026.**
A child message can still allocate even when the caller supplies an
exact-size output buffer. In this 13-byte example the child needs nine
bytes. Its packed IDs take five bytes, which opens an eight-byte vector.
Four bytes of packed flags grow it to 16. That makes two requests for a
total of 24 bytes before the writer copies the child into its parent.

**For callers.** Use `DynamicMessage::serialized_len()` when sizing a
fixed destination. Check `encode`'s result. If you can reuse a vector,
clear it between independent messages because `encode` appends.
[The fix at `ab3c266`](https://github.com/mingley/pure-protobuf/commit/ab3c266535efe557da6972f60b65be840eabd791)
makes sizing count MessageSet framing and use the same map entry fields
as the writer. It keeps the child buffer and preserves encoded bytes.

## Why keep the buffer?

We tested [writing the length and child directly](direct.patch) to avoid
the allocation and copy. On the small example, reused writes took 4.8%
fewer instructions and zero allocations. At depth 64 they took **6.66×**
the instructions. The direct variant exceeded the 1% instruction limit on
19 of 156 operations. Fresh output for 256 child words also requested memory seven
times instead of three. We rejected this variant.

The table shows Callgrind instructions per **reused write**, rounded.
The last column counts the requests and bytes on the corrected writer.
The direct variant and the peer made zero requests on these rows.

| Message | [Before](current.json) | [Corrected](sized.json) | [Direct trial](direct.json) | [prost-reflect](peer.json) | Requests / bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| 13 bytes | 2,120 | 2,112 | 2,010 | 8,013 | 2 / 24 |
| Child with 256 words | 5,281 | 5,272 | 6,328 | 9,852 | 1 / 1,027 |
| Child with 128-byte payload | 1,848 | 1,836 | 1,241 | 3,473 | 2 / 136 |
| Chain of 2 | 2,010 | 1,992 | 2,101 | 5,558 | 2 / 16 |
| Chain of 8 | 7,018 | 6,964 | 11,902 | 28,196 | 12 / 128 |
| Chain of 32 | 33,459 | 33,261 | 127,066 | 282,188 | 60 / 1,304 |
| Chain of 64 | 70,964 | 70,574 | 469,687 | 1,027,639 | 124 / 4,664 |

[Original profile](current.svg) · [Corrected profile](sized.svg) · [Direct trial](direct.svg)

The caller's `encode` preflight already visits every descendant to check
the message size. The direct trial calls `compute_size` again for every
length prefix. In the 13-byte profile that adds 312 instructions per
write while eliminating the child vector. On a chain of depth `d`, the
extra size walks visit `d(d+1)/2` nodes. Fresh `serialize` skips preflight
and checks the result after writing, but the trial still repeats those
size walks. The buffered path also has a depth cost. It copies each
descendant's bytes once per enclosing length-delimited message.

## How fast is the corrected writer?

On this AMD EPYC 9V74 host, the corrected writer reached 3×
`prost-reflect` 0.16.5 (Prost 0.14.4) on **35/52 fresh writes,
38/52 reused writes and 21/52 length calculations**. Each passing
operation reached 3× on all four timing measures in every block.
This measures parsed dynamic messages. Generated bindings, the
Google kernel and RPCs need separate comparisons.

The table gives median paired ratios across 12 rounds. Each value is
peer time divided by corrected pbrs time. Below one means the peer won.

| Case | CPU | Elapsed | p50 | p99 |
| --- | ---: | ---: | ---: | ---: |
| 13 bytes, fresh | 6.74 | 6.77 | 6.07 | 5.89 |
| 13 bytes, reuse | 5.54 | 5.53 | 5.01 | 5.29 |
| 256 child words, reuse | 1.95 | 1.95 | 1.88 | 2.01 |
| 16,384-byte child, fresh | 0.90 | 0.90 | 0.91 | 0.98 |
| 16,384-byte child, reuse | 0.92 | 0.92 | 0.95 | 1.02 |

The peer also used less CPU for both writes at 16,383 bytes. Against
the original pbrs writer, no instruction count rose over 1% and no
request count or byte total increased. Timing moved in both directions.
The largest CPU loss was sizing a 16,384-byte child, from 24.2 to
26.6 ns per call. Treat the shipped change as a correctness fix.

## Which cases protect correctness?

- The [regression tests](../../../tests/dynamic.rs) exercise `serialize`,
  `serialized_len`, appending to a vector and writing across every split
  of an exact-size sink. They cover a 127/128-byte boundary, an Edition
  group, repeated and empty MessageSets, skipped values, unknown items
  and a map with a 128-byte value. A nested MessageSet previously
  reported nine bytes for twelve bytes of output.
- C++ `protoc` encoded [the same MessageSet](child.proto). Google's upb
  and pure Python readers [verified](check_inputs.py) its extension,
  size and bytes and round-tripped all 52 benchmark inputs. An external
  [Rust consumer](check_set.rs) loads the descriptor set, reads extension
  100 and writes the same bytes into a 12-byte destination. Incomplete
  hand-built map descriptors are a pbrs-specific check. Map entries use
  a length prefix even if a field descriptor asks for delimited encoding.
- The [conformance record](conformance.json) covers the corrected source
  through Edition 2023. The two required runs and the recommended run
  each passed 5,631 binary/JSON and 909 text tests. Revisit the sizing
  change on any difference between predicted and written bytes or
  regression in that suite.

## What to try next

Keep the initial size check. Test reusing lengths collected during that
walk, with bounded storage and a safe fallback. Include siblings,
maps and groups so lengths cannot drift between fields. Require fewer
requests on the 13-byte case, no extra full subtree walks and the same
[dev-loop guard](../../plan/world-class/README.md) on all 156 operations.
Keep [the short-field controls](../reflection-short/README.md), especially
seven words and two words with two doubles.

## Replay from the repository root

Read the archived data with Python 3.12. The CSV includes all operations,
allocation counts, absolute timings and comparisons.

```sh
study=docs/evidence/reflection-child
python3 -B "$study/report.py"
python3 -B "$study/report.py" --csv > /tmp/reflection-child.csv
```

For a fresh run fetch both revisions and `205600c`. Use Linux x86-64,
Rust 1.100.0, GNU sed, patch, Valgrind 3.24.0, `protoc` 35.1 and the
[locked consumer](../reflection-person-20261207/consumer.lock) dependencies
in the local Cargo cache. The reader checks use Python `protobuf==7.35.1`.
Choose one available CPU for timing.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-child"
out="$(mktemp -d)/measure"
export CARGO_NET_OFFLINE=true
before=ddafbf05939a39c8a11a6ec62e10a7c5af3af55b
fixed=ab3c266535efe557da6972f60b65be840eabd791
bash "$study/prepare.sh" "$out"
cd "$out"
bash "$study/build.sh" current "$before"
python3 -B profile.py peer
bash "$study/build.sh" sized "$fixed"
for backend in upb python; do
    PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION="$backend" python3 -B "$study/check_inputs.py"
done
bash "$study/check_consumer.sh"
bash "$study/build.sh" direct "$fixed" "$study/direct.patch"
bash "$study/flames.sh" current sized direct
taskset -c 2 python3 -B "$study/timing.py"
python3 -B "$study/report.py" "$out"
```

[The measurement harness](fixtures.py) adds 13 inputs to the 39
[PK-18f cases](../reflection-short/inputs.py). It uses the same
[consumer operations](../reflection-packed-20261213/probe.rs). The
sources at `ddafbf0` match `205600c` for this consumer. All programs
check sizes and output bytes before timing. The reused vector is also
checked afterwards. Release builds keep debug level 1.

- Each cost row contains wire bytes, total Callgrind Ir, requests per
  operation and bytes requested per operation. Ir covers 256 operations
  or 16 for depth sweeps. The separate [allocation meter](../reflection-person-20261207/pool-reuse/meter.rs)
  counts reallocations at the new size and checks that requested and
  released bytes balance over 64 operations.
- [The time samples](samples.json.gz) contain wire bytes, batch count,
  total process CPU and elapsed nanoseconds, then p50 and p99 in
  nanoseconds from individually timed calls. The harness warms up 32
  calls and measures 2,000–60,000 per batch plus 4,096 individual calls.
  Depth sweeps use four warmups, batches of 1,024 and 1,024 samples.
  [The schedule](timing.py) rotates process order across three blocks of
  four rounds. The peer runs from the baseline binary. Clock overhead,
  host load and a single build limit comparisons, especially short tails.

Run the source checks from the repository root with the pinned
[conformance prerequisites](../../../scripts/conformance.sh).

```sh
cargo test --locked -p pbrs --lib --test dynamic --test dynamic_required_merge --test depth --test conformance_json_output --test differential_binary --test runtime --test google_shared
cargo +1.85.0 test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
cargo test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
cargo clippy --locked --all-targets --all-features -- -D warnings
./scripts/conformance.sh
cargo test --locked -p pbrs --test documentation
```
