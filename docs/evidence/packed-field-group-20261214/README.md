# Reading a tiny packed field from a shared message

**Updating `pbrs` saves one allocation when the parser detaches a
one- or two-byte packed payload.** For example, a service might
receive two IDs followed by a large binary field. On this build
the two-ID parse of a shared 64 KiB message went from three
allocation requests to two. The [user guide](../../benchmarks.md#when-does-a-packed-field-keep-the-input)
explains when a message keeps its input alive.

Try a case without compiling anything. Run from the repository root.

```sh
study=docs/evidence/packed-field-group-20261214
python3 -B "$study/report.py" shareoverread1
python3 -B "$study/report.py" read1
python3 -B "$study/report.py" --all
```

**PK-04ap, dev-loop measurements on one host.** The base is
`fadf9edbea8b6a7fc705a0d350c2ab9a80993f5c`. The runtime and regression
test are at `5f04fc691280af15cc3031f767c510c0d96578ea`. Across
92 generated Rust cases, six reached 3× Prost on both clocks and
both CPUs. All six used empty messages. **71 trailed Prost** on all
four comparisons. Those counts were unchanged. These cases emphasize
small fields. No gRPC, reflection or direct C or C++ speeds were measured.

## One ID, two messages

The [previous trace](../packed-one-read-20261214/README.md#next-experiment)
found 224 extra bytes allocated in `Rpc32`. We gave the list the same
field number in both schemas. Both messages now parse the exact bytes
`32 01 01` for one ID. `Ids32` only contains `repeated int32 ids = 6`.
`Rpc32` adds the eight siblings from the [RPC fixture](../../../proto/codec_cases.proto).
The field shares a separate allocation with seven of those siblings.

| Borrowed input, parse, sum and drop | Requests / bytes | CPU 4 | CPU 2 | pbrs speed vs Prost by CPU |
| --- | --- | --- | --- | --- |
| pbrs, `Ids32` | 2 / 120 | 58.89 ns | 59.68 ns | 0.36–0.37× |
| pbrs, `Rpc32` | 3 / 344 | 67.46 ns | 67.84 ns | 0.68–0.69× |
| Prost 0.14.4, `Ids32` | 1 / 16 | 22.31 ns | 21.95 ns | 1× |
| Prost 0.14.4, `Rpc32` | 1 / 16 | 47.59 ns | 47.31 ns | 1× |

Times are for the new build. The speed ratio uses the faster of both
linked Prost controls in each block. The larger schema took 1.13–1.14×
as much pbrs CPU time and 2.14–2.16× as much Prost time. Compare peers
on the same shape. The smaller pbrs message ran faster in absolute
terms and fell further behind its own Prost equivalent.

Shrinking the schema changes several costs at once. The
[`Rpc32` profile](new/rpc.svg) has 1,034 simulated instructions
against 759 for [`Ids32`](new/ids.svg). Of that difference,
163 were in the merge function and 109 in drop. The append function
itself took 148 in both. The larger parser has a separate
[heavy field dispatch](../../../src/codegen/parse.rs). Message sizes
are 32 versus 24 bytes for pbrs and 248 versus 24 for Prost with
`Bytes`. These results cannot predict the saving from moving a field.
[An earlier attempt](../packed-sparse-storage-20261214/README.md#alternatives)
grew the parent and slowed empty reads. We kept the layout.

## What changed

The [runtime](../../../src/packed.rs) already asked
[`Wire::should_window_span`](../../../src/lazy.rs) whether to share
the first packed run. We left that decision alone. When it says to
detach, the field now uses the same storage as a borrowed slice.
One or two bytes fit in the existing packed field allocation. Longer
payloads still get a private copy. The bytes remain lazy after validation,
including an overlong encoding such as `81 00`. The writer normalizes it
to `01`. The change needs no regeneration, new dependency or unsafe code.

We expected the second allocation to disappear for one and two bytes
in a shared frame just over 1 KiB. We also expected unchanged allocation
counts at 1 KiB and for three-byte payloads. This targets the generated
parser and subsequent reads, clones and writes.

| Shared frame and operation | Requests | Bytes requested | Simulated instructions |
| --- | --- | --- | --- |
| 1,024 bytes, parse one ID | 3 → 3 | 1,346 → 1,346 | 1,266 → 1,267 |
| 1,025 bytes, parse one ID | 4 → 3 | 1,371 → 1,347 | 1,456 → 1,267 |
| 1,025 bytes, parse and sum one | 5 → 4 | 1,387 → 1,363 | 1,836 → 1,642 |
| 1,025 bytes, read, clone, read one | 9 → 8 | 1,743 → 1,719 | 2,732 → 2,522 |
| 1,025 bytes, parse three IDs | 4 → 4 | 1,369 → 1,369 | 1,470 → 1,473 |
| 64 KiB, parse one ID | 3 → 2 | 352 → 328 | 1,297 → 1,108 |
| 64 KiB, parse two IDs | 3 → 2 | 352 → 328 | 1,305 → 1,117 |
| 64 KiB, parse three IDs | 3 → 3 | 352 → 352 | 1,311 → 1,314 |

The [first-read profile before](old/detached.svg) shows 110
instructions per call in `Wire::from_slice`. In the
[profile after](new/detached.svg) that call is gone. Appending
the run took 248 instructions instead of 354. Dropping the message
took 368 instead of 451. These are inclusive counts.

**Can the original buffer be freed?** The benchmark uses a `bytes`
sibling to set the frame size. At 64 KiB that sibling still shares
the input. Its size also explains why pbrs requests more bytes in
the 1,025-byte case, where it copies the sibling. To test release,
the [regression test](../../../tests/repeated_storage.rs) grows the
frame with repeated writes to a scalar. It verifies the last owner
is gone before reading or cloning. Use the same `Bytes::from_owner`
constructor on both sides of an allocation test. The first clone
of a fresh `Bytes` can itself allocate and hide the change.

## Compare the same ownership

The primary comparison configures Prost’s `extra` field as
`bytes::Bytes`. Both sides can retain the bytes in a 64 KiB shared
message. In the [default Prost control](vec/long.json.gz), the same
field is a `Vec<u8>`. Prost then copies the sibling during parsing.
That comparison made the 64 KiB one-ID parse look 14.49–14.76×
as fast as Prost. With `Bytes`, pbrs reached **0.80–0.85×**.
The `Vec` result is excluded from the target count.

Each cell below gives paired CPU time ratios for logical CPUs 4 and 2.
Higher than one favors the new runtime.

| Case | Old / new | Prost with Bytes / new |
| --- | --- | --- |
| `shareoverparse1` | 1.177 / 1.138 | 0.733 / 0.732 |
| `shareoverparse2` | 1.129 / 1.108 | 0.778 / 0.765 |
| `shareoverread1` | 1.108 / 1.104 | 0.562 / 0.559 |
| `shareovercycle1` | 1.115 / 1.107 | 0.528 / 0.536 |
| `sharelargeparse1` | 1.101 / 1.063 | 0.847 / 0.804 |
| `sharelargeparse2` | 1.110 / 1.120 | 0.889 / 0.823 |
| `sharelargeforward2` | 1.036 / 1.021 | 0.965 / 0.970 |
| `sharefullforward16` | 0.988 / 1.009 | 1.326 / 1.348 |

For `shareoverread1`, individual elapsed p50/p99 moved from
150/310 to 140/290 ns on CPU 4 and 150/330 to 140/291 ns on CPU 2.
Prost linked with the new runtime measured 90/210 and 90/191 ns.
The empty timer measured 20/50 ns on both. Use the [reader](report.py)
to check other tails. A 1,025-byte input also shows where the next
copy happens. The parser copies the roughly 1 KiB bytes sibling.
Prost can still share it.

## Reproduce the measurements

Use Linux with two available logical CPUs, Rust 1.100.0, protoc 35.1,
Valgrind 3.24, Bash, GNU sed and Python 3.12. Start at the repository
root with full history. This run used an AMD EPYC 9V74, Linux x86-64
and CPUs 4 and 2 in one container. Change the CPU numbers to match
your affinity mask. The scripts build the archived consumer outside
the checkout and keep raw captures there.

```sh
set -eu
study="$PWD/docs/evidence/packed-field-group-20261214"
out=$(mktemp -d)
(
    cd "$out"
    bash "$study/build.sh" old bytes
    bash "$study/profile.sh"
    python3 -B "$study/collect.py" --profile
    bash "$study/build.sh" new
    bash "$study/profile.sh"
    python3 -B "$study/collect.py" --profile
    mkdir new
    cp work.json.gz *.svg new/
    python3 -B "$study/report.py" --results . --work
    python3 -B "$study/collect.py" --cpus 4 2
    python3 -B "$study/report.py" --results . shareoverread1
)
```

The [builder](build.sh) pins the [codec consumer](../../../tests/proof/codec_benchmark/)
and [schema](../../../proto/codec_cases.proto). Both executable pairs use
release mode, thin LTO, one codegen unit and the same Cargo.lock.
Use `old vec` in another empty directory for the diagnostic variant.
[Replay those results](vec/paired.json.gz) without rebuilding with
`python3 -B "$study/report.py" --results "$study/vec" sharelargeparse1`.

The [consumer](field.rs) checks canonical bytes, a sum, appending 99
and the unmodified clone before timing. Both peers validate their
inputs. `share` passes a clone of an already shared `Bytes`. Everything
else uses the same borrowed slice. Fixture construction is outside the
measured loops. The case suffix counts IDs with values starting at 1.

| Case | Timed work |
| --- | --- |
| `parse`, `read` | Parse and drop, or also sum all IDs once |
| `cached` | Sum the previously read IDs on an existing message |
| `readedit` | Parse, sum, append 99 and serialize |
| `cycle` | Parse, sum, clone, drop the original and sum the copy |
| `forward` | Parse and serialize without requesting the IDs |
| `presentread0` | Sum an explicitly empty run. Plain `read0` parses zero bytes |
| `splitread16` | Sum eight packed runs with two values each |
| `fullforward16` | Forward with all sibling fields populated |
| `edge`, `over`, `large` | Add field 9 to reach 1,024, 1,025 or 65,536 bytes |

The last two rows only apply to `Rpc32`. Each other operation runs
on both message types. The [collector](collect.py) reverses the peer
and build order in alternate blocks. The [first capture](paired.json.gz)
and [longer capture](long.json.gz) use 16 shuffled blocks each. The
second CPU uses four times as many iterations per batch. CPU and
elapsed ratios are paired medians. The faster linked Prost time in
each block is the reference for both pbrs builds. Each p50 and p99
uses 1,024 separate timings, nearest rank, with timer overhead included.
Both captures record the empty timer and cgroup throttle events.

[Base work](old/work.json.gz) and [new work](new/work.json.gz)
include executable hashes and raw counts. The allocation build counts
each request including reallocations at its full new size. The timing
build runs without the counter. Callgrind measures only `packed_window`.
Subtract the 500-iteration instruction total from the 1,000-iteration
total and divide by 500. The [reader](report.py) checks completeness,
binary hashes and both allocation totals. This applies the
[codec comparison thresholds](../../../bench/devloop/src/main.rs)
to these custom cases. Retain the change while the targets save at
least 2% in instructions or allocations and no measured case regresses
more than 1% in instructions, allocation requests or bytes. Revert for
incorrect bytes, lost input lifetime guarantees or a repeatable breach.
These local results do not measure locks, syscalls or total retained heap.

## Check the small shared reads

Ten of the 92 pbrs operations saved one request and 24 bytes each.
The other 82 had unchanged allocation counts and requested bytes.
The largest instruction increase was 0.23% for the 64 KiB three-ID
parse. Time varied more than instructions. In the first executable,
`shareread1` without a sibling took about 6–7% more CPU even though
it retained the shared window and added just one instruction.
`sharereadedit1` also used more CPU in both shapes.

[The follow-up](recheck.json.gz) keeps the same `Bytes` setting and
compiler flags. It copies the generated Rust consumer under a second
binary name and builds both revisions again. Each of 20 blocks per
CPU compares the two original and two independently linked
executables in balanced shuffled order. The 14 controls are for
pbrs only. To replay them, run the first line. To collect fresh
data, run the remaining lines after the primary comparison.

```sh
python3 -B "$study/recheck.py"
(
    cd "$out"
    bash "$study/relink.sh"
    python3 -B "$study/recheck.py" --cpus 4 2
)
```

| Old / new CPU time | Original, CPU 4 / 2 | Relinked, CPU 4 / 2 |
| --- | --- | --- |
| `shareoverparse1` | 1.122 / 1.147 | 1.131 / 1.171 |
| `shareoverread1` | 1.091 / 1.084 | 1.086 / 1.085 |
| `sharelargeparse2` | 1.110 / 1.118 | 1.097 / 1.098 |
| `shareread1` | 0.940 / 0.951 | 0.999 / 1.010 |
| `sharereadedit1`, IDs only | 0.934 / 0.930 | 1.005 / 1.022 |
| `shareedgeparse1` | 0.998 / 0.995 | 0.988 / 0.988 |

The targeted improvements survived the second build. The larger
slowdowns on tiny shared reads and edits did not. At the 1,024-byte
boundary the relinked parser still used about 1.2% more CPU. It kept
the same allocations and added one simulated instruction. The cause
of the timing shifts is unresolved. Keep both binaries in the next
comparison. All four captures of the primary and repeat timings had
zero recorded cgroup throttle events.

## Verify correctness

[The new test](../../../tests/repeated_storage.rs) failed on the base
with three allocation requests instead of two. It covers 7, 300,
two IDs ending in zero and an overlong 1. The existing
[window test](../../../src/packed/wire_tests.rs) checks nested
shared and private windows at the original thresholds.

For an independent check, use a scratch checkout with Python protobuf
7.35.1 (upb) and protoc 35.1. The [oracle](peers.py) pads each input
to more than 1 KiB with scalar writes. The [consumer](peers.rs)
checks acceptance, exact serialized bytes and release of the shared
input for every one-byte payload of six integer types and every two-byte
`int32` payload. Both Rust input APIs matched upb on **67,072** inputs,
including 33,536 rejected payloads. The protoc command line agreed on
151 boundary examples. The expected SHA-256 of the oracle file is
`58024960c7313869066575231788cd8747d3efa94686e9027d949a7d1db704ee`.

```sh
(
    set -eu
    study="$PWD/docs/evidence/packed-field-group-20261214"
    test ! -e tests/detached_peers.rs
    PBRS_PACKED_ORACLE=$(mktemp)
    export PBRS_PACKED_ORACLE
    trap 'rm -f tests/detached_peers.rs "$PBRS_PACKED_ORACLE"' EXIT
    python3 -B "$study/peers.py" > "$PBRS_PACKED_ORACLE"
    sha256sum "$PBRS_PACKED_ORACLE"
    cp "$study/peers.rs" tests/detached_peers.rs
    cargo test --locked -p pbrs --test detached_peers
)
```

[Google v35.1 conformance](conformance.json) passed 5,631 binary/JSON
and 909 text cases in each of two required runs and one recommended
run through Edition 2023. There were no failures or skips. All 13
bundled bindings matched. The shared consumer passed 248 tests across
19 upstream suites and a local suite with its documented exclusions.
Edition 2024, Miri, fuzzing and release qualification were outside
this change. With the [pinned tools](../../../vendor/google/PIN)
and cached dependencies, run the affected checks from the root.

```sh
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo deny --offline --locked --workspace check
cargo test --locked -p pbrs --lib --test repeated_storage --test runtime --test differential_binary --test google_shared
bash scripts/regen-generated.sh --check
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
RUSTDOCFLAGS="-D warnings" cargo doc --locked -p pbrs --no-deps
cargo test --locked -p pbrs --test codegen_compat
cargo test --locked -p pbrs --test documentation
python3 -B scripts/plan-lint.py
```

## Next experiment

Start with `shareedgeparse1` and `shareread1`. Keep a 1,024-byte
control next to 1,025 bytes and measure parsing separately from the
first getter. Include an already shared `Bytes` owner on both sides
and repeat with a second linked build. Keep the slice and clone
controls. For the bytes sibling, compare lengths 4,095 and 4,096
to identify the cost of copying it. Track how much input stays live
after the caller drops its handle before considering a change to
[retention](../../../src/lazy.rs). Moving the sharing threshold
could trade speed for more retained memory.
