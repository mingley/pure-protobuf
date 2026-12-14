# Why did two long headers slow down a later write?

A single `tags` string before the headers made the generated parser reserve
room for **all remaining bytes** as potential tag entries. With two 127-byte
header values, the complete message requested **5,443 bytes per parse**.
[The generator change](../../../src/codegen/parse.rs) brought that down to
**1,123 bytes** in the same eight allocation calls. Regenerate your Rust
bindings to get the fix. The bundled `FieldMask` already has it.

This was a local comparison of generated bindings. Even after the change,
Prost requested fewer bytes and the measured writes fell short of 3× Prost.
There was no change to the map writer, raw kernel or gRPC stack.

## Inspect the measurements

From the repository root, use Python 3.10 or newer. You can read the saved
results without a Rust build.

```sh
study=docs/evidence/string-map-live-20261214
python3 -B "$study/live.py" --case sharevalueedgereuse2
python3 -B "$study/paired.py"
```

The first report compares **Prost time / pbrs time**. The second compares
**previous pbrs time / updated pbrs time** in a separate experiment. Above
one favors pbrs in the first and the update in the second. Each range spans
four medians from 16 paired blocks, using process CPU and elapsed time for
each of two executable layouts. These ranges are descriptive.

### Hold the measured writes at 8,192

The [earlier loss](../string-map-single-20261214/README.md) reappeared
when the extra 2,048 messages used for warm-up stayed alive. With 8,192
live messages the older generator still led on the shared input. With
10,240 it fell behind. This is why both counts matter when comparing
repeat writes. The table uses two entries at field 8 and a reused output
vector. Keys are three bytes and values are five bytes unless indicated.

| Input | Previous, 8,192 live | Updated, 8,192 live | Previous, 10,240 live | Updated, 10,240 live |
| --- | ---: | ---: | ---: | ---: |
| Short pair | 1.929–2.022 | 2.625–2.718 | 1.912–1.969 | 2.665–2.707 |
| 127-byte keys | 1.680–1.786 | 2.635–2.759 | 0.796–0.836 | 2.724–2.748 |
| 127-byte values | 1.166–1.322 | 2.759–2.791 | 0.729–0.781 | 2.748–2.804 |
| 128-byte values | 1.151–1.566 | 2.726–2.788 | 0.774–0.802 | 2.624–2.732 |
| 127-byte values, independent backing per input | 0.959–1.342 | 2.628–2.646 | 0.701–0.749 | 2.551–2.642 |

For 127-byte values and 8,192 live messages, the updated pbrs write used
50.40–50.86 ns of CPU per operation versus 137.45–139.28 ns for Prost.
Separate timed calls gave p50/p99 of 60/100 ns for pbrs on both CPUs,
150/260 and 150/230 ns for Prost. The earlier pbrs pairs were 90/370
and 190/400 ns. Each pair uses 16,384 observations and includes clock
cost (empty p50/p99 of 20/31 ns). Tail samples cover selected writes at
1 and 8,192 live messages. We did not collect tails at 10,240 or for parse.

The [previous](base/sharevalueedgereuse2.svg) and
[updated](guarded/sharevalueedgereuse2.svg) Callgrind profiles at 512
live messages both show about 850 instructions per write. Neither peer
allocated during those writes. The timings are consistent with a smaller
live set helping later reads. We did not measure cache misses or isolate
the allocator's placement decisions.

### What changed in parsing?

For a one-byte string the old estimate added a slot for every three
remaining wire bytes. The generator now compares the next bytes with the
canonical tag of the same field before estimating capacity. This check
only affects the reservation. The normal parser still reads non-minimal
tags, checks input and reports malformed lengths.

The [regression test](../../../tests/repeated_storage.rs) moves a 4 KiB
sibling across one repeated item without changing message contents.
Previously, moving an unknown field after a `FieldMask` path raised
requested bytes from 4,464 to 69,888 with `parse`. The updated parser
requested 4,464 in both orders. The test also checks `parse_bytes` and
generated fields 44 and 45 for strings and bytes with two-byte tags.

| Bytes per header value | pbrs requested bytes, previous → updated | Instructions per parse, rounded | Previous / updated parse time |
| ---: | ---: | ---: | ---: |
| 5 | 1,507 → 1,123 | 4,858 → 4,808 | 0.980–1.004 |
| 23 | 2,083 → 1,123 | 5,289 → 4,895 | 1.056–1.072 |
| 24 | 2,083 → 1,123 | 5,429 → 5,035 | 1.042–1.048 |
| 127 | 5,443 → 1,123 | 5,458 → 5,054 | 1.043–1.064 |
| 128 | 5,491 → 1,123 | 5,308 → 4,890 | 1.046–1.050 |

**Remaining losses.** With two 127-byte values, Prost requested only 730
bytes in 14 calls. Its parse time divided by updated pbrs time was
1.140–1.147. The four-short-header case used fewer instructions but took
longer than the previous parser (0.984–0.989). One short header ranged
from 0.962 to 1.002. Requested bytes count allocator requests, including
growth. They do not measure resident memory. The parse comparison includes
drop and uses public defaults on valid identical input. Internal field
materialization differs, so use a separate read and validation comparison
before counting this toward the full bindings target.

**Next experiment.** Two adjacent repeated items can still trigger an
estimate that includes a large subsequent field. Test runs of 2, 4 and
32 entries in both orders with a 4 KiB sibling. Measure requested bytes
and growth calls, then compare parse, first read and warmed write times.
Preserve the allocation benefit for long runs of similar entries.

## Reproduce from a checkout

Baseline `6179781db16cd10036a5fbd4038fd3ea88e51856` and updated source
`6dce6efe8a9af918dd17ab72b25241353506e1af` must be in Git history.
This run used Linux x86-64 on an AMD EPYC 9V74 VM, Rust 1.100.0, Prost
0.14.4, `protoc` 35.1, Valgrind 3.24.0, Python 3 and GNU sed. Replace 4
and 1 with two available CPU numbers. The scripts work in a fresh scratch
directory. Keep that directory to inspect each executable and profile.

```bash
repo=$PWD
study="$repo/docs/evidence/string-map-live-20261214"
work=$(mktemp -d)
(
  set -eu
  cd "$work"
  bash "$study/prepare.sh"
  bash "$study/capture.sh" base 4 1
  git -C "$repo" diff 6179781db16cd10036a5fbd4038fd3ea88e51856 \
    6dce6efe8a9af918dd17ab72b25241353506e1af \
    -- src/codegen/parse.rs src/generated > change.patch
  (cd src && git apply ../change.patch)
  bash build.sh guarded
  bash "$study/capture.sh" guarded 4 1
  python3 -B "$study/paired.py" --collect 4 1
  python3 -B "$study/live.py" --results . --case sharevalueedgereuse2
  python3 -B "$study/paired.py" --results .
)
```

### What the scripts measure

- [Preparation](prepare.sh) uses the [existing fixture](../string-map-output-20261214/maps.rs.inc)
  with [length variants](../string-map-single-20261214/boundaries.patch)
  and [live counts](live.patch). `share` passes the same `Bytes` by clone
  to both generated APIs. `distinct` copies it per message outside the
  write timer. `high` moves headers from field 8 to 16, after field 9.
  `inline` and `window` use 23 and 24 bytes. `keyedge` and `valueedge`
  use 127 bytes for the indicated string, `valueover` uses 128.
- Each input includes one `tags` entry. The consumer checks decoded
  equality with Prost and stable output capacity before and after the
  loop. It also checks exact bytes for the ordered pbrs fixture. It
  writes each instance once before cycling through the live set for
  2,048 warm-ups and 8,192 measured `encode` calls into a cleared vector.
  A count of one reuses one instance throughout. The extra 10,240 control
  visits each prepared instance exactly once in the cycle. Parsing and
  first writes are outside the write timer.
- [Capture](capture.sh) saves raw [baseline](base/) and [updated](guarded/)
  observations. In **each** build, `old` and `new` identify independently
  linked executables compiled from identical consumer source. One link
  runs on each CPU. [Peer comparisons](live.py) randomize cell and peer
  order, reversing peer order in the next block. The 10,240 control was
  collected separately on the same binaries and CPUs. [Paired](paired.py)
  timings alternate the two pbrs versions on the same CPU. Both captures
  reported zero cgroup throttle events.
- The [collector](../packed-field-group-20261214/collect.py) counts
  instructions inside `packed_window` with Callgrind and counts allocation
  calls and bytes in a separate executable. The [report](compare.py) divides
  each 500- and 1,000-operation total by its own count, including the small
  window overhead. It requires allocation totals to double and reports the
  range of instruction counts because separate processes can take different
  paths, especially with sixteen headers.

### Check the parser change

Run these commands with the pinned protobuf checkout and tools described
in the [conformance script](../../../scripts/conformance.sh).

```sh
cargo test --locked -p pbrs --test repeated_storage
cargo test --locked -p pbrs --test plugin plugin_repeated_string_same_tag_parses_32
cargo test --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml \
  --test output --test repeated_wire
bash scripts/regen-generated.sh --check
bash scripts/conformance.sh
```

All 13 bundled files matched regeneration. On clean `6dce6ef`, the
[official runner summary](conformance.json) reports 5,631 binary/JSON
and 909 text successes per pass through Edition 2023. Both required
runs and the recommended run passed with zero skips or failures.
See the [gap audit](../../gap-audit.md) for the separate compatibility
and production work.
