# Repeated strings and bytes before a large field

**Regenerate your Rust bindings** if you have a list of short strings
or byte values next to a large payload. With two one-byte strings and a
4 KiB payload on shared input, the previous parser requested **65,688
bytes** when the payload came last and **216 bytes** when it came first.
The updated parser requested **216 bytes in either order**.

The [previous change](../string-map-live-20261214/README.md) handled a
single item. With two or more, the old generator still estimated the
run length from the rest of the message. We expected counting actual
entries to cut the initial reservation without adding growth allocations.
The [generator](../../../src/codegen/parse.rs) now scans consecutive
headers, skipping each complete payload. It reserves once for the run.
The parser can then use the checked boundaries for single-byte lengths.
Longer lengths use the regular span reader. The outer loop still handles
unusual tag encodings, malformed items and the next field.

## Read the evidence

All measurements here are **dev-loop** results for generated Rust
bindings on one local VM. For a quick check from the root, use Python
3.10 or newer. No compilation is needed to inspect the saved data.

```sh
study=docs/evidence/repeated-reservation-20261214
python3 -B "$study/measure.py"
python3 -B "$study/measure.py" --case sharebytesafter32
python3 -B "$study/measure.py" --case sharebytesafter32 --swap
```

The [report](compare.py) checks executable hashes, case coverage, both
links, allocation counts and sample counts. Each `--case` view shows
median CPU and elapsed nanoseconds per operation as well as available
p50/p99 pairs. Read the two time ratios separately. **Previous / updated**
compares the two pbrs parsers. **Prost / updated** compares Prost 0.14.4
to updated pbrs. Values above one favor the update.

### What changed in allocation and instruction counts?

The targets parse one run of one-byte values before the unrelated
4 KiB field. Both implementations receive a clone of the same `Bytes`
input. Here and throughout, allocation bytes are the sum of requests,
including growth. They do not measure resident memory.

| Run | pbrs requested bytes, previous → updated | pbrs calls | Prost bytes / calls | pbrs instructions, rounded |
| --- | ---: | ---: | ---: | ---: |
| 2 strings | 65,688 → 216 | 2 | 112 / 3 | 1,442 → 1,151 |
| 4 strings | 65,784 → 216 | 2 | 128 / 5 | 1,764 → 1,467 |
| 32 strings | 67,128 → 1,560 | 2 | 1,696 / 36 | 6,272 → 6,136 |
| 2 byte values | 65,690 → 218 | 4 | 128 / 1 | 1,732 → 1,400 |
| 4 byte values | 65,836 → 220 | 6 | 128 / 1 | 2,342 → 1,940 |
| 32 byte values | 67,640 → 1,592 | 34 | 1,920 / 4 | 17,945 → 17,044 |

Requested bytes fell 97.6–99.7% on the six targets. Allocation calls
stayed level. No measured case increased pbrs requests or calls.
The largest increase in instructions was 0.84% when 32 strings cycled
through lengths 0, 3, 1 and 128. The deterministic work checks passed.
There are still timing losses below.

On a borrowed slice, input ownership can still make total requests
depend on order. Two strings and a 4 KiB payload requested 4,328 bytes
with the payload last and 4,344 with it first. The [storage test](../../../tests/repeated_storage.rs)
checks that moving the large field behind the run does not increase
requests, including field numbers 44 and 45 and an unknown sibling.

Compare the two-string Callgrind profiles [before](base/sharestringafter2.svg)
and [after](bounded/sharestringafter2.svg). Across 1,000 parses, the
`merge_inner` subtree fell from 895,000 to 745,000 instructions. The
[previous](base/sharebytesafter32.svg) and [updated](bounded/sharebytesafter32.svg)
32-value byte profiles show a tradeoff. The allocation path below
`merge_inner` got more expensive while deallocation got cheaper.
The 32 small payloads still cause separate allocations.

### What got faster, and what still loses?

Each interval spans block medians for both process CPU and elapsed
time across two separately linked binaries and the repeat with CPU
assignments swapped. In each block we run both pbrs versions and both
Prost controls. For the peer comparison we use the lower of the two
median Prost ratios per clock and link. The intervals describe these
runs, without a statistical or cross-machine guarantee.

| Shared run before payload | Operation | Previous / updated | Prost / updated |
| --- | --- | ---: | ---: |
| 2 strings | Parse | 1.005–1.084 | 0.635–0.687 |
| 4 strings | Parse | 1.083–1.123 | 0.802–0.819 |
| 32 strings | Parse | 1.007–1.044 | 1.815–1.947 |
| 32 strings | Parse and read | 1.002–1.041 | 1.776–1.837 |
| 32 strings | Warm write | 1.061–1.143 | 1.268–1.389 |
| 2 byte values | Parse | 1.038–1.113 | 0.642–0.678 |
| 4 byte values | Parse | 1.062–1.102 | 0.767–0.791 |
| 32 byte values | Parse | 0.959–0.963 | 0.652–0.655 |
| 32 byte values | Parse and read | 0.944–0.973 | 0.613–0.633 |
| 32 byte values | Warm write | 1.102–1.121 | 2.540–2.616 |

**Tradeoff.** The memory improvement came with a roughly 4% increase in
parse time for 32 byte values. Both CPU assignments showed the loss.
The mixed-length byte case also lost time at 32 items (0.932–0.955),
as did parse and read on a borrowed slice with 32 one-byte values
(0.923–0.937). The warmed writes gained time without changes to the
writer. These results support fixing the oversized reservation. They
do not establish a general speed win, the 3× goal, or a gRPC result.

For the case with 32 byte values on CPU 4 in the initial run, pbrs used
1,146 ns of CPU to parse and 153 ns to write versus 756 ns and 394 ns
for Prost. In separate samples, pbrs parse and read p50/p99 was
1,141/1,192 ns on CPU 4 and 1,162/1,222 ns on CPU 1. The previous
pairs were 1,111/1,873 and 1,102/1,152 ns. Tails vary even where a
batch average improves. The report retains both Prost controls and
the clock-only observations (20/31 ns). Each pair includes timer cost
and combines two histograms of 4,096 individual calls. Only selected
read and write cases have individual latency samples.

### Where to look next

[`LazyBytes::from_parse_span`](../../../src/lazy.rs) copies small fields
from a shared frame to avoid retaining the whole input. At 32 tiny
values, pbrs still made 34 allocation calls versus four for Prost.
Measure whether small private byte values can avoid per-item allocation
without growing `LazyBytes` or pinning a large input. Check 0, 1, 4,
32 and 256 values, both input owners, and edits after parsing. Run the
[retention test](../../../tests/runtime.rs) first. Compare the same input
with and without the large field so the cost of parsing the sibling
does not hide a regression.

## Repeat on a Linux host

Use a checkout with both commits in its history. This run used an AMD
EPYC 9V74 x86-64 VM, Rust 1.100.0, `protoc` 35.1, Prost 0.14.4, Python 3,
GNU sed and Valgrind 3.24.0. Pick two allowed CPUs and reverse them
on the second run. The example uses the assignments from this host.

```bash
repo=$PWD
study="$repo/docs/evidence/repeated-reservation-20261214"
work=$(mktemp -d)
(
  set -eu
  cd "$work"
  bash "$study/build.sh" base
  bash "$study/profile.sh" base
  git -C "$repo" diff 9b8f7b734387e6934561d4e293a862382a5c888a \
    be4351028a13a22db30849b8c34a3c92f49081c4 \
    -- src/codegen/parse.rs src/generated > change.patch
  (cd src && git apply ../change.patch)
  bash "$study/build.sh" bounded
  bash "$study/profile.sh" bounded
  python3 -B "$study/time_runs.py" 4 1
  python3 -B "$study/time_runs.py" --swap 1 4
  python3 -B "$study/measure.py" --results .
  python3 -B "$study/measure.py" --results . --swap
  size -A {base,bounded}/{field,mirror}/field.time | grep -E 'field.time|^\.text'
)
```

- [Build](build.sh) adds a `Batch` message to the existing generated
  consumer in scratch. `tags` uses field 1, `chunks` uses field 45 and
  `extra` uses field 9. Prost uses `Bytes` for both byte fields. Both
  implementations parse the same wire, with UTF-8 validation on strings.
  [The harness](batch.rs.inc) checks the field summary and exact
  re-encoding against Prost before timing. For the two consumer links,
  the executable `.text` section grew by 352 bytes, from 322,893 to
  323,245. That measures the entire optimized consumer.
- `share` passes a clone of shared `Bytes` and `slice` passes a borrowed
  slice. `before` and `after` name the position of the **4 KiB sibling**.
  `only` omits it. `vary` changes the item lengths. The final number is
  the number of repeated items.
- `parse` includes dropping the result. `read` includes parsing, reading
  the length and first byte of every value, and drop. `write` cycles
  through 512 previously parsed and encoded instances. Both peers
  encode into a cleared vector and retain capacity. Setup is untimed.
- [Profiles](profile.sh) use a separate allocator build. The [collector](measure.py)
  requires totals to double from 500 to 1,000 operations. It subtracts the
  two Callgrind `packed_window` instruction counts and divides by 500.
  Compare the [base](base/) and [updated](bounded/) raw files. An earlier
  trial read up to 32 more lengths solely for a capacity estimate. It
  added about 14% more instructions for 32 short strings before the
  payload. The selected generator reuses validated boundaries.
- [Timing](time_runs.py) uses 16 randomized blocks per CPU assignment.
  Adjacent blocks reverse order. Each process warms up 2,048 operations
  before measuring 4,096, or 1,024 for the 256-item cases. Neither set
  reported cgroup throttling.

## Verify compatibility

For the [tag width check](widths.sh), use a local checkout with the
committed source and the compiler tools available. It generates a separate
consumer for pbrs and Prost with tags from one through five bytes.
It checks both input owners and a selected `bytes` field. It also checks
that both parsers reject truncation.

```sh
bash docs/evidence/repeated-reservation-20261214/widths.sh be4351028a13a22db30849b8c34a3c92f49081c4
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --test plugin plugin_repeated_string_same_tag_parses_32
cargo test --locked -p pbrs --test codegen_compat
cargo test --locked -p pbrs --test documentation
bash scripts/regen-generated.sh --check
bash scripts/conformance.sh
```

On clean `be43510` the [pinned v35.1 conformance run](conformance.json)
through Edition 2023 passed twice in required mode and once in
recommended mode. Each run had 5,631 binary/JSON and 909 text successes
without skips or failures. The [storage tests](../../../tests/repeated_storage.rs)
also check empty items, mixed widths, non-minimal lengths and tags,
invalid UTF-8, truncation, merging and 256-item runs.

Recheck or revert the generator change and regenerate the bundled
bindings if a run loses an entry, changes error or merge behavior, grows
allocation calls on a target, or a primary instruction count regresses
more than 1% on matched builds. Track the separate timing losses in the
[gap audit](../../gap-audit.md).
