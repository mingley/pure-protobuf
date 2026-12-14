# Cloning a message with packed IDs

**Read first if both copies need the IDs.** Cloning an unread packed
field shares its bytes and leaves each copy to decode independently.
If the original already has values, the clone copies the vector. You
can [edit either copy](../../../tests/repeated_storage.rs) without
changing the other.

For one decoded ID, pbrs took **31–33 ns** of CPU time to clone and
drop the copy, down from **63–66 ns**. Prost took **8–9 ns**. Both
pbrs builds trailed Prost on **21/21** cases and reached 3× on **0/21**.
These are local dev-loop results on two logical CPUs, including the
controls. The comparison covers generated Rust bindings, independently
of gRPC and the Google-generated kernel.

## Results

The [base](https://github.com/mingley/pure-protobuf/commit/c77f09448e04665fecdfa4f49fe514a62c1aeafe)
and [new implementation](https://github.com/mingley/pure-protobuf/commit/d511c03b98f48e5c60c88f283d242a22fa31d962)
differ in how they clone a [packed field](../../../src/packed.rs).
For each input, compare the old pbrs CPU time with the new time,
then Prost's with the new time. Ratios above one favor the new code.
Each pair gives the results for logical CPUs 4 and 2. Counts show
simulated instructions per clone and drop.

| Source | IDs | Instructions | Old / new | Prost / new |
|---|---:|---:|---:|---:|
| Read, slice | 1 | 474 → 369 | 2.08 / 1.97 | 0.26 / 0.25 |
| Read, slice | 4 | 476 → 371 | 2.35 / 2.25 | 0.33 / 0.32 |
| Read, slice | 16 | 486 → 381 | 2.44 / 2.42 | 0.36 / 0.35 |
| Read, slice | 256 | 928 → 771 | 1.71 / 1.66 | 0.64 / 0.64 |
| Read, shared | 1 | 498 → 395 | 2.07 / 2.13 | 0.26 / 0.26 |
| Read, shared | 16 | 510 → 407 | 2.38 / 2.38 | 0.33 / 0.33 |
| Edited, serialized | 1 + 1 | 450 → 359 | 2.63 / 2.74 | 0.43 / 0.43 |
| Edited, serialized | 16 + 1 | 469 → 378 | 2.53 / 2.48 | 0.48 / 0.47 |
| Sparse Rpc, read, slice | 1 | 762 → 655 | 1.34 / 1.32 | 0.48 / 0.48 |
| Sparse Rpc, read, shared | 1 | 786 → 681 | 1.36 / 1.36 | 0.49 / 0.48 |
| Empty | 0 | 48 → 32 | 1.72 / 1.75 | 0.48 / 0.48 |
| Unread, slice | 1 | 239 → 226 | 1.14 / 1.24 | 0.24 / 0.24 |
| Unread, shared | 16 | 263 → 252 | 1.31 / 1.32 | 0.26 / 0.26 |
| Sparse Rpc, unread, slice | 1 | 527 → 512 | 1.16 / 1.13 | 0.58 / 0.58 |

In the [old profile](base-1000.svg), `OnceLock` initialization accounts
for 86 of 474 instructions for one decoded ID. That call disappears
in the [new profile](trial-1000.svg). Dropping the copy still costs
176 instructions. See the [old](base-profile.json) and
[new](trial-profile.json) window counts.

The median and p99 for that one-ID clone fell from 70 and 81 ns to
50 and 70 ns on [CPU 4](paired-tails.json.gz). On [CPU 2](long-tails.json.gz)
they fell from 70 and 80 ns to 50 and 70 ns. Prost recorded 30 and
31 ns in the new build on both CPUs. Individual tails can move in
either direction. For an unread sparse `Rpc`, p99 rose from 81 to
90 ns on CPU 4 and fell from 100 to 90 ns on CPU 2.

All ten decoded-clone cases used 13–22% fewer instructions. All four
cold clones also improved. Allocation counts and bytes stayed the same.
The six operations that do not clone had identical instruction counts.
No paired CPU or elapsed slowdown above 1% repeated on both CPUs across
the [first capture](paired.csv.gz) and [longer repeat](long.csv.gz).
The two linked copies of Prost differed by over 2% in six and eight
cases respectively. These measurements are sensitive to the build.

Small timing changes warrant caution. A cached sum took 2.81 ns
before and 2.96 ns after on CPU 4. The shift did not repeat on CPU 2
or in the [additional checks](adjacent4.csv.gz). Pushing an ID and
serializing after parsing was slower by 2.4% in the first capture.
The [longer check on CPU 2](adjacent2.csv.gz) also saw a 1.3% CPU
slowdown, while its counterpart on CPU 4 was flat. Neither operation
calls `clone` in the timed window. Keep both in the next comparison.

## Where the bytes go

The [previous study](../packed-small-storage-20261213/README.md) found
that the first nonempty run allocates a 104-byte box on this x86-64 host.
The field itself is one pointer. The box contains a 40-byte optional
wire view and two 32-byte caches. The
[storage test](../../../src/packed/wire_tests.rs) exercises a value of 1
encoded as `81 00`. After serializing and reading the field, the original
two bytes, the canonical byte `01` and the decoded value are all live.
Those three states cannot simply occupy the same slot.

The [probe](lifetime.rs) uses generated [Ids and Rpc](../../../proto/codec_cases.proto)
with a single packed `int64` value. Only the IDs field is populated in
`Rpc`. Each cell shows allocation requests / bytes requested. We count
the full new size of each reallocation. These numbers exclude input
construction and cannot tell you the heap's peak size.

| Step on a borrowed slice | pbrs Ids | pbrs Rpc | Prost 0.14.4, either |
|---|---:|---:|---:|
| Parse | 2 / 128 | 3 / 352 | 1 / 32 |
| Clone before reading | 1 / 104 | 2 / 328 | 1 / 8 |
| First read of that clone | 1 / 32 | 1 / 32 | 0 / 0 |
| Serialize original into a fresh vector, each of two calls | 1 / 3 | 1 / 3 | 1 / 3 |
| Read original | 1 / 32 | 1 / 32 | 0 / 0 |
| Clone after reading | 2 / 112 | 3 / 336 | 1 / 8 |
| First read of that clone | 0 / 0 | 0 / 0 | 0 / 0 |
| Push 99 on original | 0 / 0 | 0 / 0 | 0 / 0 |
| Serialize after edit | 2 / 12 | 2 / 12 | 1 / 4 |
| Serialize again | 1 / 4 | 1 / 4 | 1 / 4 |
| Clone edited original | 2 / 120 | 3 / 344 | 1 / 16 |
| Serialize edited clone | 2 / 12 | 2 / 12 | 1 / 4 |

Parsing an already shared `Bytes` saves the 24-byte private copy here.
An empty message in either library needs no allocation through both
clones and reads. After editing one ID, pbrs spends eight bytes on a
new encoded buffer and four on the output. A second serialization
reuses the buffer. A clone has its own values and starts with no cached
encoding, so its first serialization pays again.

The [baseline](base.csv) and [candidate](trial.csv) agree on all 416
measurements, including zero, one, four and sixteen IDs in both input
modes. The [checker](stages.py) compares clone counts with independent
2,000-operation batches in 13 cases. The trace serializes before reading
the original to separate those costs. The timed clone after reading
starts from a source that has only been read. Neither setup copies
a cached encoding into the destination.

## What we tried

The goal was to cut clone work after decoding (A8) without extra
allocations (A13). The old implementation created an empty cell,
then called `set` to publish a copied vector. The destination is still
private. `OnceLock::from` can construct a populated cell directly.

1. [Build the cell first](initial/trial.patch). This removed 95
   instructions on one decoded ID, but the 24-block repeat showed
   4.6% and 9.3% more CPU for an unread clone on CPUs 4 and 2.
2. [Allocate the box first](boxed/trial.patch). The 21 cases showed
   no repeated CPU or elapsed slowdown above 1%. However, an empty
   clone took 49 instructions, up from 48. That exceeds the
   [development limit](../../plan/world-class/README.md#scoreboard).
3. Keep the check for an empty field at the call site. Send only
   populated fields to the helper that allocates the box and then
   initializes its decoded cache if needed.

## How we measured

The [driver](build.sh) builds both libraries from the same schema.
Both consumers check the sum, serialized bytes, clone after an edit
and isolation of the original before timing. Both start with the same
borrowed input or clone a handle to the same already shared bytes.
These are local **dev-loop** results on one shared Linux x86-64 host.
We used Rust 1.100.0, ThinLTO, one codegen unit, Prost 0.14.4, protoc
35.1, Python 3.12 and Valgrind 3.24.

- The ten decoded cases and four cold cases measure cloning **and
  dropping** a prepared message. A cold source has been parsed. A
  decoded source has been read or edited. The edited source has also
  been serialized. The preparation stays outside the timed window.
- Seven controls cover clone plus output after an edit, parse plus
  push and first output, repeat output from unchanged wire, two full
  reads, one cached read and one read plus push. `copycached1`
  returns the single payload byte directly. The `cached-output`
  stage after an edit exercises the encoding cache. Serialization
  creates a fresh vector in both cases.
- Each capture uses 16 paired blocks, shuffled cases and alternating
  build and peer order. The repeat on another logical CPU uses four
  times as many operations per batch. Ratios are medians of paired
  ratios. Against Prost we use the faster linked copy per block. A 3×
  result requires both process CPU and elapsed time in both captures.
- Each latency distribution contains 16,384 separately timed
  operations. The clock alone took 20 ns at p50 and 31 ns at p99.
  Keep those costs in view when interpreting very small differences.
- Instruction counts subtract a 500-iteration Callgrind window from
  a 1,000-iteration window and divide by 500. Allocation windows use
  a separate build. Seven cases were repeated over 24 paired blocks
  on each CPU with five times the original batch lengths. We repeated
  all seven adjacent operations separately on the final builds. Both
  sets include the one-ID read and the cached sum.

## Repeat the checks

From the repository root with Python 3.12, replay the saved measurements.
The four Python commands only read files. The earlier attempts retain their
batch counts and controls. The final comparison also includes raw latency
samples.

```sh
study=docs/evidence/packed-lifetime-20261214
python3 -B "$study/stages.py"
python3 -B "$study/clones.py"
python3 -B "$study/clones.py" --rejected initial
python3 -B "$study/clones.py" --rejected boxed
cargo test --locked -p pbrs --test repeated_storage packed_clones_keep
cargo test --locked -p pbrs --lib cloning_a_normalized_run -- --nocapture
```

To collect fresh data, use a full checkout with history and Linux
with Valgrind, GNU patch and two allowed logical CPUs. Choose a CPU
other than the last allowed one for the repeat. `build.sh` exports the
sources to scratch space. It generates one standalone consumer and
builds the two versions with its pinned Cargo lock.

```sh
set -eu
study="$PWD/docs/evidence/packed-lifetime-20261214"
work=$(mktemp -d)
cd "$work"
bash "$study/build.sh" base
bash "$study/build.sh" trial
cd life
python3.12 -B "$study/clones.py" --capture 2
python3.12 -B "$study/stages.py" --results .
```

Run from a fresh directory for each comparison. To reproduce an earlier
attempt, substitute `initial` or `boxed` for `trial` on the second build.
Timing and instruction counts can change with the compiler, allocator,
binary layout and CPU. The paired and longer batches use the same
executables. Each capture records their SHA-256 digests.

A separate control rebuilt the unmodified `getter` consumer, which
does not benchmark message cloning. The old and new timing binaries
were byte-for-byte identical. The allocation binaries also matched.
[Recorded digests](standalone.sha256) identify the local builds.
To check this on another host after the final comparison, return to
the parent of `life` and use the same compiler profile.

```sh
cd "$work"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
manifest=src/tests/proof/codec_benchmark/Cargo.toml
cargo build --locked --release --manifest-path "$manifest" --bin getter
cmp base.time target/release/getter
cargo build --locked --release --manifest-path "$manifest" --bin getter --features allocations
cmp base.alloc target/release/getter
```

## Compatibility checks

The [public test](../../../tests/repeated_storage.rs) parses an
overlong integer from shared input, drops the original owner and
checks allocation bounds before and after reading. It verifies that
the clone keeps the input through serialization and releases it on
the first edit. A [second test](../../../src/packed/wire_tests.rs)
checks that a normalized but unread copy stays lazy and a decoded
copy keeps its values while starting with an empty output cache.

```sh
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo test --locked -p pbrs --lib --test alloc_cell --test runtime --test repeated_storage \
    --test differential_binary --test google_shared --test codegen_compat
cargo +1.85.0 test --locked -p pbrs --lib --test alloc_cell --test runtime --test repeated_storage
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only,std
cargo test --locked -p pbrs --doc
RUSTDOCFLAGS='-D warnings' cargo doc -p pbrs --no-deps --locked
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
cargo deny --offline --locked --workspace check
cargo test --locked -p pbrs --test documentation
python3 -B scripts/plan-lint.py
```

[Build a fresh alloc-only consumer](alloc.sh) with
`bash docs/evidence/packed-lifetime-20261214/alloc.sh` after installing
the `thumbv7em-none-eabi` target and fetching the locked dependencies.
The [caller](alloc.rs) compiles an unread clone and an edited clone
after reading the field.

Stable passed 414 focused tests, including the fresh offline gRPC
consumer. Rust 1.85 passed 352. With default features off, 17 storage
tests passed. The alloc-only consumer compiled for ARM. We did not
execute it on hardware. The [Google v35.1 report](conformance.json)
records 5,631 binary/JSON and 909 text cases through Edition 2023 in
each of three passes. The upstream entry point passed 248 tests in
19 Google suites and one local suite, retaining its seven
[documented exclusions](../../../scripts/test-rust-out-shared.sh).

Protoc and Python upb agreed with both Rust readers on ten valid
reads and nine truncations. The [known tenth-byte difference](../packed-first-allocation-20261213/README.md#the-tenth-byte)
remains. The offline dependency check used a local advisory snapshot.
It reported duplicate versions of `hashbrown` and `syn`. No new
dependencies, unsafe code or CI jobs. No Miri, dedicated host run,
independent user study or gRPC performance comparison in this pass.

## Next experiment

For a message with one decoded ID, the clone requests 112 bytes
in two allocations. Prost requests eight in one. The sparse `Rpc`
adds another 224 bytes in pbrs for its other fields. Separate the
cost of that storage from the cost of the packed field before
altering the representation.

First check whether an already decoded copy needs to retain the
wire owner. Test cloning followed by a read, a first write, repeated
writes and an edit. Track the lifetime of the shared input after
dropping the source. Check overlong varints, fixed-width NaN bits,
custom codecs and frame boundaries. Discard any change that needs
to re-encode previously reusable bytes on common forwarding paths.

Revisit this change if the decoded clone loses the 2% instruction
gain or a primary control regresses by over 1% in repeatable local
measurements. A canonicalization, isolation or lifetime failure
also requires a rollback.
