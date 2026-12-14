# One-byte values on shared protobuf input

With `Message::parse_bytes`, a default `bytes` field containing one byte
can now outlive its input without a separate allocation. Update the
`pbrs` runtime to get this behavior. The shared input can still be held
by other fields in the same message.

The [previous measurement](../repeated-reservation-20261214/README.md)
found that 32 one-byte fields still made 34 allocation requests. The
[parser](../../../src/lazy.rs) detached each small value to avoid keeping
a large input alive. We expected an immutable table of all 256 octets
to remove those requests. A single-byte view of the table fits in the
existing `LazyBytes::Owned` representation and stays shareable. The
storage types, setters, borrowed parsing policy and explicit
[`Config::bytes`](../../../tests/proof/codegen_parity/bytes.md) selections
are unchanged. The latter can still keep the input alive.

## Compare the saved results

These are **dev-loop** measurements of generated Rust bindings on one
x86-64 VM. Run the following from the repo root with Python 3.10+.
The summary checks both CPU assignments, binary hashes, paired samples,
allocation totals and Callgrind counts. A case report includes absolute
times and any individual latency samples.

```sh
study=docs/evidence/shared-byte-values-20261214
python3 -B "$study/bytes.py" --summary
python3 -B "$study/bytes.py" --case sharebytesafter32
python3 -B "$study/bytes.py" --case sharebytesafter32 --swap
python3 -B "$study/bytes.py" --case sharebytespairafter32
```

Both peers receive a clone of the same shared `Bytes` for these cases.
Prost can keep a slice of the input for a small value. Default pbrs
fields detach it. The run comes before a 4 KiB sibling unless marked
`only`. Each ratio divides the earlier pbrs or Prost time by updated
pbrs time. Higher is better for updated pbrs. The ranges span four
linked-binary and CPU combinations.

| Values and operation | Prior CPU | Prior elapsed | Prost CPU | Prost elapsed |
| --- | ---: | ---: | ---: | ---: |
| 2 × 1 B, parse | 1.021–1.099 | 1.022–1.099 | 0.666–0.701 | 0.677–0.700 |
| 4 × 1 B, parse | 1.164–1.190 | 1.164–1.193 | 0.912–0.946 | 0.909–0.946 |
| 32 × 1 B, parse | 2.206–2.238 | 2.210–2.233 | 1.438–1.475 | 1.432–1.476 |
| 32 × 1 B, parse and read | 2.121–2.161 | 2.124–2.166 | 1.339–1.375 | 1.340–1.383 |
| 32 × 1 B, warm write | 1.006–1.055 | 1.004–1.055 | 2.521–2.703 | 2.534–2.716 |
| 32 × 1 B only, parse | 2.013–2.077 | 2.004–2.071 | 1.474–1.518 | 1.480–1.521 |
| 256 × 1 B only, parse | 2.195–2.235 | 2.197–2.238 | 1.504–1.595 | 1.505–1.588 |
| 32 × 2 B, parse | 0.977–1.014 | 0.977–1.015 | 0.649–0.668 | 0.648–0.668 |
| 32 × 23 B, parse | 0.967–1.016 | 0.963–1.016 | 0.645–0.675 | 0.645–0.674 |

For 32 one-byte values plus the sibling, updated parse and read
p50/p99 pairs were 530/581, 531/651, 570/611 and 551/621 ns across
the two links and CPU assignments. In the same builds, Prost measured
731/771, 731/771, 731/942 and 741/771 ns. Individual timings include
timer overhead (20/31 ns). Each pair combines two 4,096-call histograms.
Only selected reads and writes have tails. For 32 entries plus the sibling, warm
write p99 went from 211 to 250 ns on the first link on CPU 4 despite identical
instruction counts. Without the sibling, prior / updated warm write
elapsed time ranged from 0.939 to 1.024 for 32 entries.

## Where the work went

- All six target parses (2, 4 and 32 entries with and without the
  sibling) took two allocation calls, down from 4, 6 and 34. Callgrind
  instructions fell by 20–68%. At 32 plus the sibling, requested bytes
  changed from 1,592 to 1,560. Prost requested 1,920 in four calls.
  Totals count every allocation and growth request, including the full
  new size. They do not measure resident memory.
- In the [before](base/sharebytesafter32.svg) and
  [after](bounded/sharebytesafter32.svg) profiles of 1,000 parses,
  `LazyBytes::from_parse_span` fell from 7.36 to 1.53 million inclusive
  instructions. Dropping the repeated vector fell from 4.58 to 0.99
  million. Total instructions per parse fell from 17,043.5 to 5,419.
  See also [two entries before](base/sharebytesafter2.svg) and
  [after](bounded/sharebytesafter2.svg). Both optimized consumer
  executables grew by 256 bytes of `.rodata` and 64 bytes of `.text`.
- This meets the [dev-loop work rule](../../plan/world-class/README.md#scoreboard).
  No measured allocation total grew. The largest instruction increase
  was 0.93% on the 23-byte control. The two-byte control had a similar
  cost. Both still made 34 calls against four for Prost. Mixed lengths
  (0, 3, 1 and 128 bytes in a cycle) went from 26 calls to 18.

**Next experiment.** Isolate repeated values between 2 and 4,095 bytes.
Try one detached allocation for a run, including mixed lengths. Check
how much memory a single surviving element keeps alive. Preserve clone
and edit independence, shared output, field size and the 4,096-byte
threshold. Also isolate the two allocations for short runs, where Prost
uses one. These results leave the 3× goal open. Reflection, the kernel
and gRPC endpoints need separate measurements.

## Reproduce on Linux

This run used an AMD EPYC 9V74 VM, Rust 1.100.0, `protoc` 35.1,
Prost 0.14.4, GNU sed and Valgrind 3.24.0. Start at the repository root
with both commits in history. Choose two allowed CPU IDs and reverse
them on the second pass. The candidate uses the prior runner's `bounded`
label. The `git show` step below installs the updated runtime into the
scratch source tree.

```bash
repo=$PWD
study="$repo/docs/evidence/shared-byte-values-20261214"
revision=3d4dcd916d15e1781725a06863ce30fcd3ae978a
work=$(mktemp -d)
(
  set -eu
  cd "$work"
  bash "$study/build.sh" base
  bash "$study/profile.sh" base
  git -C "$repo" show "$revision:src/lazy.rs" > src/src/lazy.rs
  bash "$study/build.sh" bounded
  bash "$study/profile.sh" bounded
  python3 -B "$study/bytes.py" --collect 4 1
  python3 -B "$study/bytes.py" --swap --collect 1 4
  python3 -B "$study/bytes.py" --results . --summary
  size -A {base,bounded}/{field,mirror}/field.time | grep -E 'field.time|^\.(text|rodata)'
)
```

- [Build](build.sh) starts at `5f8fdadf1084301c3ea1bf43de6c6f289084c4b9`.
  The [consumer](../repeated-reservation-20261214/batch.rs.inc) checks a
  decoded summary and exact re-encoding against Prost before timing.
  `Batch.chunks` uses field 45 and `extra` uses field 9. Prost generates
  `Bytes` for both. `share` clones the input and `slice` borrows it.
  `before` and `after` locate the sibling. `empty`, `pair`, `short`,
  `below` and `limit` mean payload lengths 0, 2, 23, 4,095 and 4,096.
- `parse` includes drop. `read` also touches the length and first byte
  of each value. `write` cycles through 512 prepared messages and
  reuses a cleared output vector with sufficient capacity.
- [Profiles](profile.sh) use separate allocation counters. The
  [verifier](bytes.py) requires totals to double from 500 to 1,000
  operations. It subtracts the two Callgrind counts for `packed_window`
  and divides by 500.
  Inspect the [base](base/) and [updated](bounded/) raw data.
- The [runner](../repeated-reservation-20261214/time_runs.py) warms up
  2,048 operations before timing 4,096 (1,024 for 256 items). Each
  assignment has 16 randomized blocks with reversed adjacent orders.
  The summary takes median paired ratios, retaining the faster of
  the two Prost controls per comparison. No cgroup throttling events
  were recorded.

## Verify behavior

Use a populated Cargo cache and a complete checkout of the pinned
Google sources, including `rust/test`. The selected-byte consumer imports
`google/protobuf/timestamp.proto`. If your `protoc` is a standalone
[pinned build](../../../scripts/build-pinned-protoc.sh), give it an
adjacent include directory in scratch as shown below.

```sh
tools=$(mktemp -d)
mkdir "$tools/bin"
cp "${PROTOC:-target/pinned-protoc-build/protoc}" "$tools/bin/protoc"
ln -s "$PWD/third_party/protobuf/src" "$tools/include"
export PROTOC="$tools/bin/protoc"
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --test codegen_compat
cargo test --locked -p pbrs --test fuzz_parse --test conformance_json_output
python3 -B tests/proof/codegen_parity/run.py --only bytes --output "$tools/controls"
cargo test --locked -p pbrs --test documentation
bash scripts/regen-generated.sh --check
bash scripts/conformance.sh
CARGO_BUILD_JOBS=1 bash scripts/test-rust-out-shared.sh --offline
```

Before the change, the [allocation regression](../../../tests/repeated_storage.rs)
measured 258 calls and 12,568 requested bytes for all 256 possible octets,
against two calls and 12,312 bytes for the same number of empty fields.
The test checks the full encoded output. [Runtime coverage](../../../tests/runtime.rs)
also verifies frame release, edits to a clone, and singular, map and
repeated values through generated APIs.

On clean `3d4dcd9` the [Google v35.1 runner](conformance.json) passed
through Edition 2023 twice in required mode and once in recommended
mode. Each pass had 5,631 binary/JSON and 909 text successes without
skips or failures. The separate Rust shared suite passed 248 tests
across 19 upstream suites and one local suite, with
[seven documented exclusions](../../../scripts/test-rust-out-shared.sh).

The [selected-byte comparison](../../../tests/proof/codegen_parity/bytes.md)
passed 39 cases and 21 selector checks. It also reproduced two known
limitations. Removing a parsed duplicate key can reveal an earlier pbrs
value. With reflection off, complex schemas outside the typed subset
can lack JSON and text methods. Older eager parents can also copy
selected child payloads. These checks provide functional evidence only.

Revert the runtime change if any octet changes, a detached field pins
its frame, shared output needs a new allocation, or a matched primary
case adds over 1% instructions or allocation requests. Retest on dedicated
hardware before making broader performance claims.
