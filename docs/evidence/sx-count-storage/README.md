# SX Large reads still pay to unpack 1,000 fields

**December 15, 2026 · PK-33j · local dev-loop · [Shipping results](../sx-final-bytes/README.md#standard-sx-results) · [Replay](#replay)**

**Keep the current runtime.** Storing small unsigned payloads in the
packed field saved 1,000 allocation requests per shared parse and
231 per slice parse. The next read still made 1,025 requests.

Shared parse plus full read had lower CPU and p50 in all 12
rechecks with the wider build. Slice p50 lost nine comparisons.
With just counts in each record, the first read after a shared parse was
**19.4% slower at p50 and 21.9% slower at p99**. Parsing and reading
together got faster on that same control. That extra time matters when a
caller receives an already parsed message.

These are diagnostics on the [reconstructed inputs](../sx-codec/README.md#reproduce-and-interpret).
They measure the generated Rust libraries on one host. The standard
SX driver batches calls and omits the full read.

## What storage buys

The [1,000 SX records](widths.txt) each contain a single packed
`uint32` field followed by other data. The 6,000 values occupy
11,225 wire bytes. All the runs fit in 5–16 bytes. On this host the
[base parser](https://github.com/mingley/pure-protobuf/blob/c2d5ac4b507ffc68e47ab9f05c1beb1287b48bcf/src/packed.rs#L586-L644)
can store one or two detached bytes in the field's existing allocation.
Larger runs can require a private copy. Shared input has a separate
[window policy](../../../src/lazy.rs) to limit how much of the
caller's buffer a small field can retain.

We tested keeping up to one decoder block (16 bytes) inside that
same allocation for detached unsigned 32-bit runs. If a parent is
already suitable for sharing, the field still uses it. Both builds
validate the payload before storage. Later runs still merge, and
the encoder and generated bindings are unchanged. Signed fields
depend on their window for [canonical forwarding](../../../src/packed.rs).
Only codecs opting into `REUSE_CANONICAL_UINT32` get the larger limit.

- [First build](trial.patch.gz) added a third variant next to the
  existing window and two-byte storage. It saved allocations but
  crossed the 1% instruction limit in two small shared-input controls.
- [Second build](wide.patch.gz) widened the existing short variant.
  It produced the same allocation and retention counts as the first.
  Both are experimental patches against [`c2d5ac4`](https://github.com/mingley/pure-protobuf/commit/c2d5ac4b507ffc68e47ab9f05c1beb1287b48bcf).

### Why slices saved 231 allocations

Every record has an 11-byte name and a final note of 16–63 bytes.
A [final string](../../../src/lazy.rs) can stay inline when no parent
exists and the payload fits the [26-byte capacity](../../../src/string.rs).
Exactly 231 notes fit. The other 769 records still copy a parent
for the note. Removing the notes saved a full 1,000 requests with
the experiment. Removing the names still saved only 231.

| Private wire copies | [Base](../sx-final-bytes/trial/copy.txt) | [Second build](wide/copy.txt) |
| --- | ---: | ---: |
| Slice, whole fixture | 1,001 / 112,694 B | 770 / 94,684 B |
| Slice, no final blob | 1,000 / 96,310 B | 769 / 78,300 B |
| Shared, whole fixture | 1,000 / 11,225 B | 0 / 0 B |

Inline payloads still copy bytes. These counters measure only copies
into a private `Wire`. The 231 records total 18,010 bytes, matching
the difference between the two slice counters. The previous base
capture uses the same runtime at `d2cd5c4`.

### What stays alive

Each entry shows **base / wider storage / Prost 0.14.6** in
live heap bytes. The first-record column holds a clone alone, with
the source, message and other records dropped. The [base](base.jsonl),
[wider storage](wide/trial.jsonl) and [peer](prost.jsonl) profiles
cover 54 ownership checks each. No retained total increased.

| Records, input | Parsed | Fully read | First alone |
| --- | ---: | ---: | ---: |
| Original, slice | 453,328 / 430,816 / 210,265 | 482,128 / 459,616 / 210,265 | 320 / 240 / 43 |
| Original, shared | 466,026 / 435,826 / 210,265 | 494,826 / 464,626 / 210,265 | 264 / 240 / 43 |
| Counts only, slice | 379,408 / 349,208 / 159,897 | 408,208 / 378,008 / 159,897 | 240 / 216 / 16 |
| Two runs, slice | 466,712 / 460,168 / 210,265 | 466,712 / 460,168 / 210,265 | 256 / 256 / 43 |
| Without counts, slice | 318,288 / 318,288 / 181,465 | 318,288 / 318,288 / 181,465 | 136 / 136 / 27 |
| Without notes, slice | 401,448 / 326,888 / 170,897 | 430,248 / 355,688 / 170,897 | 304 / 240 / 27 |
| Without names, slice | 448,144 / 428,624 / 199,265 | 476,944 / 457,424 / 199,265 | 312 / 240 / 32 |
| Without leaves, slice | 424,792 / 403,848 / 210,265 | 453,592 / 432,648 / 210,265 | 296 / 216 / 43 |

The fixture variants keep the header and final blob. They can change
collection capacities and sharing decisions, so their differences
overlap. Removing the leaf avoids one pbrs request per record.
Prost holds it inline. After a full read the wider build still holds
more than twice as much heap as Prost on both original inputs.

### Where the first read allocates

In both builds the first full read of the original message took
**1,025 requests for 29,200 bytes** on either input. The arrays
retained 28,800 bytes. A cached read made zero requests.
[Decoding the packed values](../sx-record-counts/README.md) grows
25 arrays twice. Prost populates its vectors during parsing.
Splitting every original field into two runs forces pbrs to merge
the values during parsing. That makes the first read allocation-free
but raises the total cost.

| Work, including parse and drop | Base requests | Wider requests | Prost requests |
| --- | ---: | ---: | ---: |
| Slice, unread | 4,004 | 3,773 | 3,812 |
| Slice, full read | 5,029 | 4,798 | 3,812 |
| Shared, unread | 4,003 | 3,003 | 3,811 |
| Shared, full read | 5,028 | 4,028 | 3,811 |
| Slice, two runs, full read | 5,802 | 5,573 | 3,812 |
| Slice, counts only, full read | 4,029 | 3,029 | 1,812 |
| Slice, clone and read | 8,032 | 7,801 | 6,815 |
| Slice, forward | 4,018 | 3,787 | 3,826 |
| Slice, read, edit and write | 6,443 | 6,212 | 4,226 |

## Time and control cases

The [paired runs](wide/times.jsonl) use each of the six orders of base,
wider storage and Prost once per cell. CPU is the median of process
means. Wall p50 and p99 are medians of individual-call percentiles.
Each entry is **base / wider storage / Prost** in microseconds.

| Original `Large` | CPU | p50 | p99 |
| --- | ---: | ---: | ---: |
| Slice parse and drop | 260 / 247 / 285 | 242 / 236 / 267 | 463 / 381 / 469 |
| Slice full read | 305 / 321 / 304 | 292 / 298 / 285 | 523 / 542 / 546 |
| Shared parse and drop | 262 / 223 / 279 | 248 / 211 / 261 | 437 / 375 / 441 |
| Shared full read | 304 / 277 / 282 | 295 / 268 / 271 | 439 / 396 / 431 |

The wider build led Prost in **4/6** shared full-read p50 pairs and
**0/6** slice full-read pairs. Against base, it saved **10.39%**
of shared full-read instructions and **5.60%** on a slice. Fewer
instructions did not translate to consistently lower latency on
slices. See the shared full-read profiles for [base](sx-shared-read-base.svg)
and [wider storage](wide/sx-shared-read-trial.svg), and the same
comparison on [slices](sx-slice-read-base.svg) with [wider storage](wide/sx-slice-read-trial.svg).

The [first trial](trial.jsonl) had two instruction increases over
the 1% control limit. Forwarding 32 records from a shared buffer
with a 16-byte count field rose **1.28%** when a boolean followed
and **1.51%** when the count field came last. The wider variant
changed those by **−0.05%** and **+0.15%**. Its largest increase
across these 108 operations was **0.50%** on a slice with the
17-byte count field last. Both variants used fewer requests and
requested fewer bytes in 52 operations, with no increases.

### Which effects repeated?

We [repeated 18 cells](wide/repeat.jsonl) covering every case with
higher p99 in at least five of six pairs or higher CPU or p50 in
all six. Each row below shows the median paired change against
base in 12 process groups. Negative means faster. The last two
columns show wins against base and the p99 movement of a second
run of the same base executable. This last control captures timing
noise for one build.

| Work | CPU | p50 | p99 | p50 / p99 wins | Base again p99 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Slice parse and read | +2.77% | +1.18% | +4.45% | 3 / 5 | +5.34% |
| Shared parse and read | −8.47% | −9.78% | −8.81% | 12 / 6 | +3.45% |
| First read after slice parse | +5.86% | +4.82% | +16.63% | 1 / 2 | +7.35% |
| First read after shared parse | −9.92% | −9.21% | −10.99% | 12 / 10 | −4.65% |
| Counts only, first read after slice parse | +5.01% | +7.02% | +4.86% | 1 / 4 | +5.10% |
| Counts only, first read after shared parse | +14.36% | +19.37% | +21.91% | 0 / 1 | +5.44% |
| Counts only, shared parse and read | −9.53% | −8.91% | −11.45% | 12 / 11 | −6.68% |
| Shared forward, 16 bytes last | −1.54% | −1.65% | −5.18% | 11 / 8 | +1.47% |

The one-byte shared control with a following field saw a 22% p99
increase while the second base run rose 21%. The 16-byte forwarding
tail loss did not recur. Even the control without counts had a
3% slice parse p50 loss. Avoid attributing every timing movement to
the packed storage itself.

## Why keep the current layout?

The wider build passed 236 library and 74 repeated-storage tests.
The [separate packed controls](#signed-fields-and-other-packed-controls)
caught regressions in operations outside the SX fixture. Although
only unsigned 32-bit payloads got a larger storage limit, the
representation of a short run changed for every codec. **11 of 53**
pbrs operations exceeded the 1% instruction limit. All matched in
allocation requests and requested bytes.

| Control | [Base instructions](prefix/base-work.json) | [Wider storage](prefix/trial-work.json) | Change |
| --- | ---: | ---: | ---: |
| One signed ID before 128 bytes of samples | 902 | 923 | +2.33% |
| Read one ID | 1,038 | 1,059 | +2.02% |
| Clone one unread ID and 64 KiB of samples | 470 | 475 | +1.06% |

PK-33k starts from the shipping implementation. Isolate the
[decoded vector and first cache initialization](../../../src/packed.rs)
while keeping the small signed-field layout. Retest both first
access and the full lifecycle, including the counts-only control.
The two storage patches here are excluded from the runtime.

## How the tests work

[The consumer](counts.rs) extends the [individual-call probe](../sx-record-decode/README.md#measurement-boundaries).
Both implementations return owned messages from a slice or a clone
of an existing `Bytes` owner. The first and cached read operations
exclude parsing and destruction. Cached reads do a complete first
read before the timer. Both consume all fields, including the blob.
Prost has already unpacked its arrays during parsing. Compare the
whole parse and read to judge the two libraries.

The remaining operations include destruction. Clone parses, clones
the unread message, drops the original and reads the copy. Keep
retains the first record only. Forward parses and serializes into
a fresh buffer. Edit also reads every field and appends 99 to
each array before writing. The split case merges two adjacent
packed runs with the original values and canonicalizes to the
original wire bytes. The boundary controls keep the header and
use 32 records, with the count field last or followed by a boolean.

Both executables check both inputs against generated Prost values
and canonical bytes, including a clone separated from its parent,
edits, nonminimal varints, and a truncated first value in a later
run. Each profile counts four operations, then uses Callgrind on a
separate timing binary for eight. The allocation probe measures
requested heap bytes including replacement allocations. Live totals
include any retained input owner and exclude allocator overhead.

[The main comparison](measure.py) pins each process to CPU 0. It
uses 1,001 individual operations per process on the original and
boundary cases, 201 on modified 1,000-record inputs. [The recheck](repeat.py)
uses 1,001 on all 1,000-record cases and 10,001 on the smaller
controls. The host recorded no cgroup throttling in the three
dedicated timing windows. These short runs can screen for regressions.
They cannot establish service tail latency or performance on other
machines. The [first](hashes.txt) and [second](wide/hashes.txt)
captures use the same base binaries. Both use the base executable
for Prost. The [first timings](times.jsonl) and its [slice](sx-slice-read-trial.svg)
and [shared](sx-shared-read-trial.svg) profiles are retained for comparison.

## Replay

From the repository root with Python 3.12, print the full matrix
for each build. Times are in nanoseconds. The last three columns
in the main comparison are paired changes in CPU, p50 and p99.

```sh
d=docs/evidence/sx-count-storage
python3 -B "$d/measure.py"
python3 -B "$d/measure.py" replay "$d/wide"
python3 -B "$d/repeat.py"
```

### Collect fresh data

Use the [pinned SX setup](../../../bench/sx/README.md#compare-the-rust-codecs)
through fixture verification. We used Rust 1.100.0, protoc 35.1,
Valgrind 3.24.0, Linux 6.18.64 and an AMD EPYC 9V74 host.
Use Bash with a clean checkout. The temporary worktree is detached
at the [base commit](https://github.com/mingley/pure-protobuf/commit/c2d5ac4b507ffc68e47ab9f05c1beb1287b48bcf).

```sh
set -euo pipefail
root=$PWD
d="$root/docs/evidence/sx-count-storage"
work=$(mktemp -d)
export CARGO_TARGET_DIR="$work/target"
git worktree add --detach "$work/src" c2d5ac4b507ffc68e47ab9f05c1beb1287b48bcf
python3 -B "$d/widths.py" | cmp - "$d/widths.txt"
bash "$d/prepare.sh" "$work/tools"
(cd "$work/src" && bash "$work/tools/build.sh" "$work/base")
for role in base prost; do
    python3 -B "$d/measure.py" profile "$work" --role "$role"
done
for variant in trial wide; do
    out="$work"
    if [[ $variant == wide ]]; then
        out="$work/wide"
        mkdir "$out"
        cp -r "$work/base" "$work/base.jsonl" "$work/prost.jsonl" "$out/"
    fi
    gzip -dc "$d/$variant.patch.gz" | git -C "$work/src" apply -
    (cd "$work/src" && bash "$work/tools/build.sh" "$out/trial")
    python3 -B "$d/measure.py" profile "$out" --role trial
    for trace in "$out"/*.cg; do python3 -B "$work/tools/flame.py" "$trace"; done
    taskset -c 0 python3 -B "$d/measure.py" pair "$out"
    python3 -B "$d/measure.py" replay "$out"
    if [[ $variant == wide ]]; then
        (cd "$work/src" && cargo test --locked -p pbrs --lib --test repeated_storage)
        taskset -c 0 python3 -B "$d/repeat.py" run "$out"
        python3 -B "$d/repeat.py" "$out"
        (cd "$work/src" && bash "$root/docs/evidence/sx-final-bytes/copy.sh") |
            cmp - "$d/wide/copy.txt"
    fi
    gzip -dc "$d/$variant.patch.gz" | git -C "$work/src" apply -R -
done
git worktree remove "$work/src"
```

### Signed fields and other packed controls

Use the [earlier packed-prefix consumer](../packed-prefix-20261214/README.md)
to check unrelated signed and fixed-width operations. This separate
proof suite pins Prost 0.14.4 and uses ThinLTO. Compare pbrs to
itself within this build. Keep those results separate from the SX
comparison with Prost 0.14.6.

```sh
root=$PWD
d="$root/docs/evidence/sx-count-storage"
(cd "$d/prefix" && python3 -B "$root/docs/evidence/packed-prefix-20261214/prefix.py" --work)
```

To rebuild and profile the 53 controls on both revisions, use
[the adapter](prefix.sh) in a new directory.

```sh
root=$PWD
(cd "$(mktemp -d)" && bash "$root/docs/evidence/sx-count-storage/prefix.sh" "$root")
```
