# Sharing large packed fixed-width fields

[Every measurement](table.md) · [Equal iteration counts](equal.md) · [Allocation counts](heap.csv) · [Replay](#reproduce)

For a shared 64 KiB field, parsing and reading all 16,384 values took
**2.93 µs of CPU**, down from 4.22 µs. Prost took 22.05 µs. A second run
on another core of the same machine measured 2.90, 4.19 and 24.19 µs
respectively. The second core is a control. Independent hardware is pending.

| Start with one shared 64 KiB `fixed32` run | Earlier | New | Prost 0.14.4 | Prost / new CPU | Bytes requested, earlier → new |
| --- | ---: | ---: | ---: | ---: | ---: |
| Parse and drop | 1.37 µs | 0.14 µs | 21.40 µs | 148.50× | 65,656 → 104 |
| Parse and sum every value | 4.22 µs | 2.93 µs | 22.05 µs | 7.49× | 131,192 → 65,640 |
| Parse, size and write | 2.53 µs | 1.46 µs | 31.05 µs | 21.93× | 65,656 → 104 |
| Parse, edit last value, size and write | 3.96 µs | 2.53 µs | 32.64 µs | 13.27× | 131,192 → 65,640 |

The table shows median process CPU per operation from the first run and
medians of paired ratios. **Use the read row if you need the values.**
pbrs defers decoding and Prost builds a vector immediately. For the
largest lazy parses the measured batches can be very short, especially
with equal counts. Don't extrapolate parse-only ratios to other work.

A separate Callgrind 3.24 replay of parse and sum measured
[170,290 → 104,499 simulated instructions](profile.json) per full read.
Subtracting eight reads from sixteen removes the common preflight.
The [earlier](base-16.svg) and [updated](fast-16.svg) flame graphs
include one preflight and sixteen reads. Instruction counts are
independent of the CPU and elapsed-time measurements.

## Which messages benefit

[Generated parsers](../../../src/codegen/parse.rs) use
[`append_fixed_span`](../../../src/packed.rs) on fixed32, fixed64, sfixed32,
sfixed64, float and double fields. On `parse_bytes` the first nonempty
run can retain a shared `Bytes` view if it weighs at least 32 KiB and
covers at least a quarter of the logical input. A saturated root length
is ineligible. Merging subsequent runs uses the existing copy path.
Slice input keeps private storage. Existing generated code can still
call `append_fixed_run`.

**Retained memory matters.** A small slice of a large backing allocation
can pin the whole allocation as long as a message or a copy holds the
view. Requested bytes exclude that caller-owned memory, input construction
and the reusable output buffer. [Storage tests](../../../tests/repeated_storage.rs)
cover edits, clones, drop, invalid widths, split fields and the size
threshold. The earlier build copied even an eligible 32 KiB field.

Of 80 combinations, 20 requested fewer bytes and 60 were unchanged.
For two 32 KiB runs the full read improved by 1.23× in both schedules.
For eight 32 KiB runs the first run is too small a fraction of the input.
Do not assume speedups on private or short inputs. For instance, the
5 MB slice read took about 6% more CPU than the earlier build in the first
schedule. No case lost over 2% to both earlier controls in both schedules.

## Scope and controls

All 80 cases cleared 1.5× Prost in each of 16 elapsed-time pairs.
76 cleared 2× and 74 cleared 3×. CPU counts were 80, 77 and 75.
The lowest elapsed ratio was 1.58× on a shared 5 MB edit. This is one
field of one generated message. Keep the [140-case survey](../../benchmarks/README.md#generated-rust)
separate. These numbers don't cover the Google kernel, reflection or RPCs.

We used Linux x86-64 on a shared AMD EPYC 9V74, Rust 1.100.0 release,
[11a7f18](https://github.com/mingley/pure-protobuf/commit/11a7f18f97a633990d406f4cf8ec8de36ba7cad2)
and [d8f0a51](https://github.com/mingley/pure-protobuf/commit/d8f0a519b3af1a8c4a562b32174e43b3f458f1cc)
on December 16, 2026. Neither interval recorded cgroup throttling.
[Executable hashes](pins.sha256) identify the captures. Paths and debug
information may affect local hashes.

- [The driver](merge.rs) builds identical TestAllTypesProto3 wires with
  Prost. Both bindings get a slice or clone the same kind of Arc-backed
  `Bytes` each iteration. One untimed preflight checks canonical size and
  bytes. Timed reads verify the sum. All operations include parse and drop.
  The size test stops before encoding. Edit sets the final value to `u32::MAX`.
- [The schedule](compare.py) runs all four positions and predecessor
  pairs twice, shuffling whole comparisons. The earlier executable runs
  twice, unchanged. [CPU 2](times.csv.gz) calibrates batch sizes per
  implementation, aiming for at least 2.5 ms with a 32,768 iteration cap.
  [CPU 1](equal.csv.gz) uses the same count for each arm of a case.
  The first schedule runs Prost from the earlier binary, the second from
  the updated binary. Each row records total process CPU and elapsed ns.
- Separate binaries count allocation and reallocation requests, requested
  bytes and extra peak live bytes for one operation after preflight.
  A final check requires live bytes to return to the starting value.

## Reproduce

Run from the repository root with Python 3.11 or later. First verify
the saved results.

```bash
d=docs/evidence/packed-fixed-shared
python3 -B "$d/test_compare.py"
python3 -B "$d/compare.py" | diff -u "$d/table.md" -
python3 -B "$d/compare.py" --equal | diff -u "$d/equal.md" -
```

To measure again use a checkout with both revisions, the locked crates
cached and CPUs 1 and 2 available. Keep builds off the machine during
measurement. Record cgroup counters around each timing run.

```bash
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true
d=docs/evidence/packed-fixed-shared
out=$(mktemp -d)
bash "$d/build.sh" 11a7f18 "$out/base"
bash "$d/build.sh" d8f0a51 "$out/fast"
taskset -c 2 python3 -B "$d/compare.py" heap "$out" > "$out/heap.csv"
cat /sys/fs/cgroup/cpu.stat > "$out/pre"
taskset -c 2 python3 -B "$d/compare.py" time "$out" | gzip -n > "$out/times.csv.gz"
cat /sys/fs/cgroup/cpu.stat > "$out/post"
cat /sys/fs/cgroup/cpu.stat > "$out/pre-equal"
taskset -c 1 python3 -B "$d/compare.py" equal "$out" | gzip -n > "$out/equal.csv.gz"
cat /sys/fs/cgroup/cpu.stat > "$out/post-equal"
cp "$d/compare.py" "$out/"
python3 -B "$out/compare.py" > "$out/table.md"
python3 -B "$out/compare.py" --equal > "$out/equal.md"
bash "$d/profile.sh" "$out" > "$out/profile.json"
cargo test --locked -p pbrs --test repeated_storage
```
