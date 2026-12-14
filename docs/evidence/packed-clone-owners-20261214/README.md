# What a cloned packed field keeps alive

A cached message can keep an entire frame alive through one packed
field. Even reading the values first can leave the clone holding
a reference to the input.

If you own the source, [take a mutable view](../../benchmarks.md#keep-the-values-without-keeping-the-input)
before cloning when that reference matters. For `repeated int32 ids`,
`let _ = source.ids_mut();` keeps the values and lets this field
release the bytes. It also invalidates cached output. Measure the
whole operation when deciding whether to do this for speed.

Both approaches use **the same runtime** at
`34ad218a2d2175c4f5671eb92f547198c5f36a7f`. The test at
`8d67a40a3c9d696dc0825bab271533890bfd2e24` covers the generated API.
We ruled out [five automatic changes](#rejected-versions).

## Input lifetime

We parsed an `Rpc32` from shared bytes, then cloned it before reading,
after reading or after serialization. For the last two states, compare
cloning directly with [taking the mutable view first](prepare.patch).
We dropped the original, checked the owner, read the copy and serialized
twice. The [probe](owners.rs) compares output with Prost on the same
input, including after pushing another ID.

| Input | After parse | Unread clone alone | After read or serialization, ordinary clone | After taking the mutable view |
|---|---|---|---|---|
| 1,024-byte frame, one ID | live | live | live | released |
| 1,025-byte or 64 KiB frame, one ID | released | released | released | released |
| 1,024-byte view into 64 KiB, one ID | live | live | live | released |
| 64 KiB frame, 4,095 one-byte IDs | released | released | released | released |
| 64 KiB frame, 4,096 one-byte IDs | live | live | live | released |

[Live](owners.json) means a weak handle could still acquire a strong
reference. This measures ownership. The weak handle itself keeps the
allocation reserved until the check ends. We did not measure RSS or
allocator reuse. Prost released the input during parsing in all six cases.

The mutable view let go of the input even **before** cloning in this
fixture. Other fields and earlier clones can keep their own references.
The [generated test](../../../tests/repeated_storage.rs) also checks an
overlong 1. The view requested one allocation for an unread field and
none after reading or serializing. The original and its copy both
emitted the canonical 1 and remained independent after an edit.

## Is preparing the source faster?

Measure how often you clone the same message. For one shared ID,
a clone and drop took **28–29% less CPU time** once the
mutable view had already released the input. Including parsing and
preparation reduced the ratio to **1.03–1.04×**. At 16 shared IDs,
the full cycle was effectively tied. We recommend using the view
for ownership reasons when the caller can afford to decode.

Each pair below gives median CPU ratios on logical CPUs 4 and 2.
Divide ordinary pbrs or Prost time by prepared pbrs time. Above
one favors the prepared copy.

| Operation | IDs | Ordinary / prepared | Prost / prepared |
|---|---:|---:|---:|
| Clone, slice input | 1 | 1.29 / 1.38 | 0.38 / 0.38 |
| Clone, shared input | 1 | 1.39 / 1.41 | 0.38 / 0.39 |
| Clone, shared input | 16 | 1.27 / 1.30 | 0.48 / 0.48 |
| Clone sparse Rpc32, shared | 1 | 1.14 / 1.21 | 0.57 / 0.59 |
| Clone and read, shared | 1 | 1.29 / 1.31 | 0.42 / 0.42 |
| Clone and serialize, shared | 1 | 1.22 / 1.21 | 0.37 / 0.36 |
| Clone and serialize twice, shared | 1 | 1.12 / 1.13 | 0.54 / 0.55 |
| Clone, edit and serialize, shared | 1 | 1.07 / 1.09 | 0.48 / 0.48 |
| Full cycle, slice | 1 | 1.05 / 1.07 | 0.34 / 0.34 |
| Full cycle, shared | 1 | 1.03 / 1.04 | 0.33 / 0.33 |
| Full cycle, shared | 16 | 1.00 / 1.00 | 0.86 / 0.86 |
| Full cycle, sparse Rpc32, shared | 1 | 1.05 / 1.06 | 0.53 / 0.53 |

**Neither approach met 3× Prost on any of 21 cases.** Both trailed on
20, including the four full cycles. The only win over Prost was a
control with no clone, repeated serialization of one ID at 1.13×.
See [all pairs](paired.csv.gz) and [longer batches](long.csv.gz).
The unread one-ID control ran the same operation in both builds, yet
its ratios moved from 1.05 to 0.75. Extra runs gave
[1.06](check4.csv.gz) and [0.97](check2.csv.gz). Treat small gaps
cautiously. The linked Prost controls moved by over 2% in four cases
on CPU 4 and one on CPU 2.

### Where time and allocations went

For one shared ID, the [ordinary clone](base-1000.svg) used
[397 simulated instructions](base-profile.json). The
[prepared clone](trial-1000.svg) used [360](trial-profile.json).
`clone_boxed` fell from 187 to 167, including the disappearance
of `Bytes` sharing work. The full cycle **increased** from 1,378 to
1,390 instructions. The cost of releasing the input shifts into
preparation.

| One shared ID | Ordinary pbrs requests / bytes | Prepared pbrs | Prost |
|---|---:|---:|---:|
| Clone and drop | 2 / 108 | 2 / 108 | 1 / 4 |
| Full cycle | 4 / 228 | 4 / 228 | 2 / 20 |

On [CPU 4](paired-tails.json.gz), the clone p50/p99 in ns changed
from 50/70 to 40/41. On [CPU 2](long-tails.json.gz) it went from
50/61 to 40/41. The full cycle held at 130/160 on CPU 4 and moved
from 130/151 to 130/161 on CPU 2. Prost in the prepared build took
30/31 and 30/40 for the clone and 60/61 on both CPUs for the full
cycle. The clock alone took 20/31.

## Rejected versions

An earlier decision can cost more than the reference it saves.
The pbrs-only screening runs isolate the alternatives.

- [Looking up the decoded values first](early/trial.patch) added three
  instructions to an unread clone. A slice went from 226 to 229 and
  a shared input from 252 to 255. Both exceed the 1% development limit.
- [Installing the wire after allocating the box](late/trial.patch)
  moved those counts to 244 and 268.
- [Choosing the allocation before cloning values](split/trial.patch)
  added just one instruction to both. The unread one-ID slice was
  still slower in [24 longer pairs on CPU 4](split/check4.csv.gz)
  and [24 on CPU 2](split/check2.csv.gz). Old/new CPU ratios were
  0.91 and 0.94. We rejected this version too.
- [Isolating the decoded vector copy](leaf/trial.patch) cut the
  unread cases to 215 and 243 instructions. The [CPU 4](leaf/check4.csv.gz)
  and [CPU 2](leaf/check2.csv.gz) runs still slowed down on both
  and on the edited clone. Fewer simulated instructions alone gave
  the wrong recommendation.
- [Cloning directly into a lazy destination](direct/trial.patch)
  raised the unread counts to 243 and 266 and lost all 14 timing
  pairs on both cases. Its decoded shared clone looked promising
  in isolation at 348 instructions versus 397.

We kept the lazy, already decoded, edited and forwarding paths
unchanged. These experiments apply only to codecs that re-encode
their values. Packed `int64` and fixed-width codecs can reuse the
original bytes.

## What the comparison covers

These are local **dev-loop** measurements on one shared x86-64 Linux
host. [Build both peers](build.sh) with Rust 1.100.0, ThinLTO, one
codegen unit, Prost 0.14.4 and protoc 35.1. We used Python 3.12 and
Valgrind 3.24. [PK-04ai](../packed-lifetime-20261214/README.md) used
`int64`. Its forwarding fast path would miss the effect on `int32`.

The [caller patch](prepare.patch) uses `PREPARE_COPY=no` for ordinary
clones (`base`) and `yes` for taking a mutable view before a clone
(`trial`). The equivalent Prost call takes a mutable slice of its
existing vector, which the optimizer can remove. Neither path changes
the IDs. We took the view only on nonempty fields. The empty control
skips the view, as the guide recommends. Run this in an empty directory to avoid reusing an old library
with a newer timestamp than the source archive. We discarded one such
build after the owner check detected it.

We generated `Ids32` and `Rpc32` with the packed element type changed
to `int32` for both peers. Each sparse RPC contains only IDs. Both
consumers start from the same canonical one-byte IDs. They validate
values, edits, output and isolation before timing. The
[original driver](../packed-lifetime-20261214/lifetime.rs) uses
borrowed slices or cloned handles to already shared `Bytes`. Both
the source and input handles stay alive while timing clones. The
ownership probe above runs separately.

- Six cases clone and drop a message after reading the IDs. Four
  [additional cases](windows.rs) include a read, one write, two writes
  or an edit and write on that clone. Serialization uses a fresh output
  vector for each call. These ten cases exclude source preparation.
- Four `cycle` cases include parsing, reading, optional preparation,
  cloning, dropping the source, reading the copy and dropping it.
- Seven controls cover an empty message, three unread clones, a clone
  after editing and serialization, parsing plus a push and first write,
  and repeat output after the first serialization. The last two skip cloning.
- [Each capture](compare_owners.py) uses 16 shuffled paired blocks
  with alternating build and peer order. The second logical CPU runs
  four times the batch lengths. We use medians of paired ratios and
  take the faster linked Prost in each block. Reaching 3× requires
  both CPU and elapsed time on both captures.
- Each p50 and p99 uses 16,384 separate observations, including timer
  cost. Callgrind subtracts a 500-iteration window from 1,000 and
  divides by 500. A separate executable counts allocation and
  reallocation requests, including requested bytes. Nine controls use
  24 extra pairs per CPU at six times the original batch length.

## Replay

From the repository root, read the saved data without building.

```sh
study="$PWD/docs/evidence/packed-clone-owners-20261214"
python3 -B "$study/compare_owners.py"
for v in early late split leaf direct; do
    python3 -B "$study/compare_owners.py" --rejected "$study/$v/pre.csv.gz"
done
```

To rebuild, use a checkout with the pinned history.
From the same shell, choose a second allowed logical CPU other than
the highest allowed CPU. Our second CPU was 2.

```sh
(
    cd "$(mktemp -d)"
    bash "$study/build.sh" base
    bash "$study/build.sh" trial
    cd owners
    python3 -B "$study/compare_owners.py" --capture 2
)
```

For each rejected version, use a fresh directory, run `build.sh screen`
instead of `build.sh base`, replace `trial` with `early`, `late`, `split`,
`leaf` or `direct` and run `--screen` in place of `--capture 2`. This
smaller pbrs-only check uses 14 paired blocks and triples the batch
lengths. For the split and leaf versions use `--screen 2` to capture
the longer controls too.

## Compatibility

Use the public regression test, then the wider checks from the root.

```sh
cargo test --locked -p pbrs --test repeated_storage packed_int32_mut
cargo test --locked -p pbrs --lib --test repeated_storage
cargo +1.85.0 test --locked -p pbrs --test repeated_storage
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo clippy --locked -p pbrs --test repeated_storage -- -D warnings
cargo test --locked -p pbrs --test documentation
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
```

The test commit passed 222 library and 36 storage tests on stable,
36 storage tests on Rust 1.85 and 17 without default features.
The [pinned Google v35.1 runner](conformance.json) passed 5,631 binary
and JSON cases and 909 text cases in each of three runs through
Edition 2023. The Rust compatibility check passed 248 tests across
19 Google suites and one local suite with seven
[documented exclusions](../../../scripts/test-rust-out-shared.sh).
The dependency check used the local advisory snapshot.

## Next experiment

The one-ID clone of `Ids32` requested 108 bytes after a read. A
sparse `Rpc32` requested 332, one extra 224-byte allocation. The same
gap appears before reading at 104 and 328 bytes. The
[field placement rule](../../../src/codegen/naming.rs) puts `ids` in
the [generated](../../../src/codegen/messages.rs) `Box<Rpc32Cold>`
with method, path, user, meta, tags, headers and extra. Populating
only `ids` still needs that box.

Compare keeping the packed field handle directly on the message
against this layout. Measure empty, scalar-only, IDs-only and
fully populated messages. Check the size of the parent, parse cost,
first read, clone, edit, cached output and full cycles from slices and
shared bytes. Include generated-code compatibility and alloc-only checks. Keep the
current representation if the 2% instruction or allocation target
fails, a primary control regresses over 1%, or wire compatibility,
owner lifetime or edit isolation changes. See the
[development rule](../../plan/world-class/README.md#scoreboard).
