# Byte ownership during edits

[Two changes](../) were tested together and separately from
[46b439dd](https://github.com/mingley/pure-protobuf/commit/46b439dd8e0ed517ad5eff0fcb55bb046371b013).
[Empty values](../empty-header.patch) use the immutable default header.
[Ownership transfer](../move.patch) converts a unique buffer to a vector,
trimming any spare capacity to limit retention by a small slice.
**Keep the combined change disabled.**

## Ownership costs

The [public API test](driver.rs) constructs, detaches and destroys
`ProtoBytes`. The [15 cases](owners.md) include a vector with 512 spare
bytes, a slice starting at offset 257, an alias retained throughout the
test and a borrowed slice copied into a fresh owner. Capacity after
detachment equalled the value length. A separate build counted allocations.
CPU times include destruction and use 12 pairs with alternating order.
[Samples](samples.csv) · [binaries](binaries.sha256)

| Input | Before ns | Both ns | Paired speedup | Wins | Allocation requests |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unique 64 KiB | 2,474.6 | 1,253.1 | 1.985× | 12/12 | 2 → 1 |
| Shared 128 B | 16.0 | 18.2 | 0.880× | 0/12 | 1 → 1 |
| Spare capacity, 8 B | 38.7 | 77.5 | 0.492× | 0/12 | 3 → 3 |
| Slice, 8 B | 51.2 | 96.7 | 0.530× | 0/12 | 3 → 3 |

## Generated messages

With both patches, [17 of 18 first edits](full/tables.md) improved against
Before. The [full comparison](full/raw.csv.gz) led in 148/280 cases against
Before, 227 against FASTTABLE, 236 against C upb and 267 against Google
Rust upb. All ten editable parses still lost to both C builds. Seven cases
fell below 0.95× Before. Cloning and reading the tiny request took
23.5 ns against 17.2 ns (0/10 wins). Empty scan reached 0.932×.
[Held bytes](full/held.csv) matched Before. Only the 18 first edits
changed [allocation counts](full/alloc.csv).

[Sixteen replacement cases](edits/results.md) include payloads of 0, 1, 8
and 128 bytes. Both changes together beat Before on all 16 paired medians
and each FASTTABLE mode in eight. Two eight-byte cases won just 5/10
pairs against Before. Editing one value to empty took two requests in
place of four. Replacing it with 128 bytes used five in place of six,
from 368 to 240 requested bytes. FASTTABLE still edited that singleton
in 60.3 ns with a copy, against 169.8 ns for the trial.
[Samples](edits/raw.csv.gz) · [allocations](edits/alloc.csv)

## Build sensitivity

The [four combinations](layouts.md) isolate each patch under default
release settings and with one codegen unit. These [3,456 rows](layouts/samples.csv)
cover 54 cases in eight balanced blocks, including every loss below 0.95×
in the first comparison. The combined tiny-request result changed to
1.004× and 1.040×. Three other cases fell below 0.95× with one unit.
The empty header alone improved 16 and 17 of the 18 edits respectively,
but lost all eight pairs on alternating long edits in the default build
and empty encoding in the single-unit build.
[Stabilizer](https://people.cs.umass.edu/~emery/pubs/stabilizer-asplos13.pdf)
explains why changing layout can affect measurements. These two settings
also change optimization opportunities and cannot identify a cause.

## Empty header alone

At 90fac1e3 the [full comparison](header/tables.md) improved on Before in
156/280 cases. It beat FASTTABLE in 228, C upb in 240 and Google Rust in
267. The [18 first edits](header/alloc.csv) were the only cases with
changed allocation counts. Seventeen improved in paired time. Editing a
singleton took 140.9 ns, down from 158.5 ns. FASTTABLE took 44.5 ns.
All ten editable parses still trailed both C peers.
All [held counts and bytes](header/held.csv) matched the baseline.
[Full samples](header/raw.csv.gz) · [binaries](header/binaries.sha256)

**Keep disabled.** Editing the alternating 1,024-element case reached
0.969× and 0.980× Before in two runs, winning 3/10 blocks both times.
It also lost under both build settings above. The `draw16` parse moved
from 1.054× to 0.903× on unchanged binaries. The first run completed the
[batch inputs](header/batch-only.csv.gz) before a missing `records.pb`
link interrupted the [allocation checks](header/batch-only-alloc.csv).
The full run started from scratch after restoring the link. The two
sets are separate. All 27 generated tests and strict Clippy passed.

## Replay

Use the [kernel prerequisites](../../../../benchmarks/running.md), CPU 3
or a free substitute, and a new directory. Timings were serialized.
[Versions](full/versions.txt) · [hashes](full/binaries.sha256)

```bash
data="$PWD/docs/evidence/scheduling-20261219/mutable"
out=$(mktemp -d)
base=46b439dd8e0ed517ad5eff0fcb55bb046371b013
git worktree add --detach "$out/source" "$base"
bash "$data/transfer/replay.sh" "$out/owners" 3
(
  cd "$out/source"
  git apply "$data/empty-header.patch" "$data/move.patch"
  cargo test --locked -p pbrs --no-default-features --lib --test repeated_storage --test upb_kernel
  cargo test --locked -p pbrs --all-features --lib --test repeated_storage --test upb_kernel
  bash bench/kernel.sh "$out/check" --test
  BUILD_ONLY=1 bash bench/kernel.sh "$out/kernel" "$base"
  taskset -c 3 python3 -B bench/kernel/compare.py "$out/kernel"
  taskset -c 3 python3 -B docs/evidence/upload-20261219/held.py "$out/kernel"
  git apply -R "$data/move.patch" "$data/empty-header.patch"
)
(
  cd "$out/source"
  git apply "$data/empty-header.patch"
  BUILD_ONLY=1 bash bench/kernel.sh "$out/header" "$base"
  taskset -c 3 python3 -B bench/kernel/compare.py "$out/header"
  taskset -c 3 python3 -B docs/evidence/upload-20261219/held.py "$out/header"
  git apply -R "$data/empty-header.patch"
)
bash "$data/transfer/edits.sh" "$out/source" "$out/kernel" "$out/edits" 3
bash "$data/transfer/layouts.sh" "$out/source" "$out/kernel" "$out/layouts" 3
python3 -B bench/tables.py kernel "$data/transfer/full/raw.csv.gz" --cases
```

The combined tree passed 335 no-default-feature and 462 all-feature
tests, 27 generated tests, Clippy and the thumbv7em-none-eabi check.
Six focused Miri tests used strict provenance, including a panicking
external owner, aliases, oversized buffers, empty defaults and arena fusion.
The test for exact-size transfer failed against the original copy.
