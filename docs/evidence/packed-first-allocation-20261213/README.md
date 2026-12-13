# Does allocating four slots up front help?

[The previous experiment](../packed-split-growth-20261213/README.md)
sometimes saved a resize by looking for evidence of five values in two
payloads. It also slowed nine reads. The first trial here changes only
the initial allocation. It never looks at any payload byte to choose a size.

**Keep the current parser.** Starting with four slots saved instructions
but left the number of allocations unchanged and slowed four full reads.
[Two validation shortcuts](#validation-before-the-first-read) also missed
the [development thresholds](../../plan/world-class/README.md#scoreboard).
Across the expanded 40-case comparison, the current bindings reached
3× Prost on **0/40** full reads and trailed it on **31/40**.
The [new tests](https://github.com/mingley/pure-protobuf/commit/b23ee28ed2835a0a48506fc51274c081475e8008) cover
[where a tenth byte is valid](#the-tenth-byte) with examples for four
readers. The production code is unchanged.

## Reproduce the comparison

From the repository root, replay the saved results with Python.
The first script covers 32 reads and the second covers 40.
The Rust test checks allocation limits, overlong values and incomplete
runs using both slice and shared input.

```sh
study=docs/evidence/packed-first-allocation-20261213
python3 -B "$study/../packed-split-growth-20261213/generated.py" --results "$study/generated"
python3 -B "$study/validation.py"
cargo test --locked -p pbrs --test repeated_storage packed_split_growth -- --nocapture
```

## Which work disappears?

The [trial](trial.patch) starts a new vector with four slots only when
a second nonempty payload meets a lazy first payload. Each must be
shorter than 16 bytes, below the bulk decoder's threshold. Among
built-in codecs only `VarintI64` meets the full-width reuse condition.
Both runs still validate independently. Previously decoded vectors and
storage supplied by a caller keep their original capacity.

[The four-value profile](profiles/sharesplit4/base-1000.svg) shows 110
instructions in `RawVec::grow_one` per operation. Of those, 41 belong to
`malloc`. [Starting with space for four](profiles/sharesplit4/trial-1000.svg)
still has to allocate. It saves 62 instructions in `append_validated`
and leaves all 108 validation instructions in place. With eight pairs,
`realloc` costs 482 instructions both [before](profiles/shareeight16/base-1000.svg)
and [after](profiles/shareeight16/trial-1000.svg). The later resizes
still happen.

## Generated reads

These are local **dev-loop** measurements of generated Rust bindings,
categories A5 and A13. The [consumer](../../../tests/proof/codec_benchmark/Cargo.toml)
decodes the same message, sums all IDs and drops the result in both
libraries. A slice borrows the input. The shared case clones the same
kind of `Bytes` handle for each operation. The reader checks the values,
canonical output and rejection of a truncated run before measuring.

The eight target reads involve two runs each. Ratios are paired median
process CPU time on logical CPUs 4 / 2. Above 1 favors the trial. Requests
and total bytes include growth and are identical in both pbrs builds.

| Input | IDs | Instructions | Requests / bytes | pbrs before / trial | Prost / trial |
|---|---:|---:|---:|---:|---:|
| shared | 4 | 1300 → 1238 | 2 / 136 | 1.041 / 1.031 | 0.457 / 0.461 |
| shared | 5 | 1709 → 1647 | 3 / 200 | 1.037 / 0.997 | 0.548 / 0.547 |
| shared | 6 | 1891 → 1829 | 3 / 200 | 1.008 / 1.014 | 0.590 / 0.594 |
| shared | 8 | 1935 → 1873 | 3 / 200 | 0.990 / 0.993 | 0.604 / 0.606 |
| slice | 4 | 1384 → 1324 | 3 / 176 | 1.037 / 1.020 | 0.450 / 0.444 |
| slice | 5 | 1793 → 1733 | 4 / 240 | 1.032 / 1.013 | 0.589 / 0.584 |
| slice | 6 | 1975 → 1915 | 4 / 248 | 1.026 / 1.021 | 0.573 / 0.576 |
| slice | 8 | 2019 → 1959 | 4 / 248 | 0.968 / 1.011 | 0.592 / 0.606 |

All eight lowered instruction counts by 2.97–4.77%. Four of 32 full
reads slowed by more than the [1% limit](../../plan/world-class/README.md#scoreboard)
in both captures. They were 16 IDs in two runs from a slice, 12 in three
runs from a shared buffer, and 32 in eight runs in both modes. The last
two ran 3–5% slower. Neither the baseline nor this trial reached 3× Prost
on any full read. All 24 short reads lost to Prost.

The [first capture](generated/paired.json) and [repeat](generated/long.json)
used the same executables and recorded zero throttle events. Within
each of 16 shuffled blocks, the comparison takes the faster of the two
linked Prost 0.14.4 copies. Those copies differed by over 2% on 8 and
10 of the 32 reads respectively. See the [paired samples](generated/paired.csv.gz)
and [four times longer repeat](generated/long.csv.gz) for process CPU
and elapsed time. Callgrind uses the difference between 500 and 1,000
iterations. Allocations use separate binaries. Neither [input ownership](generated/owners.json)
nor the [168 wide allocation controls](generated/allocations.json) changed.

For four shared IDs in two runs, p50 / p99 changed from 121 / 170 ns to
120 / 160 ns on [CPU 4](generated/paired-tails.json.gz) and 121 / 150 ns
to 120 / 150 ns on [CPU 2](generated/long-tails.json.gz). In the
trial-linked copy, Prost took 60 / 100 and 60 / 70 ns respectively.
Each distribution has 16,384 individual reads. Timer overhead was
20 / 31 ns. These small differences in pbrs median latency provide
little evidence of an improvement.

## Validation before the first read

Both validation trials started from `7182f55` with the original allocation
policy. For the first trial, we kept all 32 full reads and added eight
slice inputs. Four exercise short payloads with four to nine bytes.
The others have one byte, ten one-byte values, a negative ten-byte
value or a full 16-byte block.

**Whole payloads under ten bytes.** When a short payload ends in a byte
below `0x80`, every integer is complete. Overflow is impossible because
the payload contains at most 63 value bits. The [first validator](validate.patch)
used this shortcut on complete payloads shorter than ten bytes. On its
four targets, instructions fell by 2.09–4.23% and the paired process CPU ratios were 1.02–1.07×.
However, 16 shared IDs in two runs took 2.3% and 2.2% longer even though
both versions used 2,950 instructions and four allocation requests.

We repeated that case with 14–18 IDs, alternative input and split
layouts, and all four targets. Each [repeat](validation/generated/neighbors.json)
used the [original binaries](validation/generated/paired.json), 24 paired
blocks and 160,000 operations per batch. The 16-ID slowdown persisted
at 2.4% and 1.6%. The 15- and 17-ID cases also slowed by more than 1%
on both CPUs. The 16-ID payloads have 27 and 30 bytes, so the shortcut
never ran for that case. The timing data alone cannot explain the
slowdown. We kept the current validator.

**The final nine bytes.** The [second validator](tail.patch)
starts at the value boundary left by the bulk decoder, or at byte zero.
If the last byte terminates, a value *starting* within the last nine
bytes cannot overflow. Any earlier start still requires validation to
the end of that value, even if it finishes inside those nine bytes.
When the final byte is a continuation, the original scalar loop checks
the entire remainder. This preserves which error is reported first.

[Instruction counts](instructions.csv) list baseline and trial side by side.
Use the patch name in the first column to distinguish the three experiments.
The last six rows cover the final-nine trial's four targets and two controls.

The table shows Callgrind instructions per read. Only the whole-payload
variant went on to timing. Its CPU columns compare baseline time to
trial time, then Prost time to trial time, on CPUs 4 / 2.

| Slice input | Current | Whole payload | Final nine | Current / whole | Prost / whole |
|---|---:|---:|---:|---:|---:|
| Four one-byte IDs | 1,003 | 982 | 988 | 1.022 / 1.021 | 0.435 / 0.442 |
| Nine one-byte IDs | 1,887 | 1,836 | 1,842 | 1.036 / 1.031 | 0.765 / 0.782 |
| Four two-byte IDs | 1,065 | 1,020 | 1,026 | 1.046 / 1.056 | 0.609 / 0.615 |
| One nine-byte ID | 1,055 | 1,011 | 1,017 | 1.074 / 1.038 | 0.395 / 0.400 |

The [final-nine variant](tail/builds.sha256) saved only 1.50% on
four one-byte IDs, below
the 2% target. One negative ID
rose from 1,071 to 1,082 instructions (+1.03%) and
six shared IDs in two runs
from 1,891 to 1,910 (+1.005%). We stopped at that screen. There are no
latency or throughput claims for it.

### Why count the first read?

In the whole-payload comparison, both builds lost 31/40 full reads and
reached 3× on 0/40. A case must pass on both CPU and elapsed time in
both captures. For the unchanged parser, these are paired median ratios
of Prost CPU time to pbrs CPU time in the same two captures.

| Generated operation | CPU 4 | CPU 2 |
|---|---:|---:|
| Parse and drop 256 mixed IDs from a slice, one run | 8.98× | 9.06× |
| Parse, sum and drop the same IDs | 1.56× | 1.56× |
| Parse, sum and drop the same IDs in eight runs | 1.26× | 1.26× |
| Parse, sum and drop one one-byte ID from a slice | 0.32× | 0.33× |

In the first row pbrs validates the payload and defers decoding.
It is a separate control excluded from the full-read count. Across the
six 256-ID full reads, including shared input, pbrs reached 1.22–1.57×.
The two largest ratios, 2.86–2.89×, come from padded frames that
overwrite a scalar many times and contain just one packed ID.

The [CPU 4](validation/generated/paired-tails.json.gz) and
[CPU 2](validation/generated/long-tails.json.gz) samples show little
change at p50. Four two-byte IDs took 80 ns in both builds. Their p99
rose from 120 to 130 ns and from 81 to 100 ns respectively. One nine-byte
ID had the same 80 ns median and its p99 fell from 110 to 91 ns and
from 100 to 90 ns. The clock alone took 20 / 31 ns at p50 / p99.

## The tenth byte

The public [Rust integration test](../../../tests/runtime.rs) parses field
76 of `TestAllTypesProto3` through `parse` and `parse_bytes`. For the
first nine widths, it sets the last byte to `02` and checks the value
and output. A final `80` is incomplete. A second valid run holding 1
cannot finish it. This must fail during parse, even when no one reads
the field.

| Packed `int64` payload | pbrs and Prost 0.14.4 | protoc 35.1 and Python upb 7.35.1 |
|---|---|---|
| Zero to eight `80` bytes then `02` | 2 shifted left by seven bits per `80` | Same |
| One to nine `80` bytes followed by a separate valid run | Reject | Reject |
| Eight `80` bytes then `01 02` | Two values, 2⁵⁶ and 2 | Same |
| Nine `80` bytes then `02` | Reject overflow | One value, 0 |

The last case asks for bit 64, beyond a 64-bit integer. It matches
the [known overflow difference](../packed-ten-byte-20261212/README.md#compatibility).
The check applies per integer. A tenth **payload** byte can start a
new value. A tenth **integer** byte has only one payload bit left.

The [scalar comparison](../../../src/wire.rs) exercises all continuation
patterns of lengths 0 through 15, with terminators 0, 1, 2 and 127. All 262,140
comparisons include exact error values. Run the public example, then
the independent [Rust](rust-peers.sh) and [Google](short_peers.py) consumers
from a checkout with cached Cargo dependencies, protoc 35.1 and Python
protobuf 7.35.1 using upb.

```sh
study=docs/evidence/packed-first-allocation-20261213
cargo test --locked -p pbrs --lib short_varint_validation
cargo test --locked -p pbrs --test runtime short_packed_varints
bash "$study/rust-peers.sh"
python3.12 -B "$study/short_peers.py"
```

## Next experiment

Start with [a single one-byte ID](validation/profiles/readones1/base-1000.svg).
On a slice, the current reader took 920 instructions and three allocation
requests for 160 bytes through the first read. Prost took 332 instructions
and one request for 32 bytes. The paired Prost / pbrs CPU ratios were
0.322 and 0.330. Even [four shared IDs in two runs](profiles/sharesplit4/base-1000.svg)
took two requests for 136 bytes against one for 32.

Trace the requests for zero, one and four IDs through parse, first read,
a second read and drop. Use both slice and shared input, with matching
lifetimes in Prost. Separate the input copy, the boxed [field
storage](../../../src/packed.rs) and the decoded vector. Check message
size and sparse messages before moving any state inline. Keep the full
read, first mutation, frame and [owner controls](../packed-share-20261213/README.md)
so deferring work or retaining a large buffer cannot hide a regression.

## Verify the implementation

Runtime baseline `7182f55`. The source at
[`b23ee28`](https://github.com/mingley/pure-protobuf/commit/b23ee28ed2835a0a48506fc51274c081475e8008)
adds tests only. Re-run the focused checks from the repository root.
The conformance commands use the pinned Google sources and runner as
described in [the conformance script](../../../scripts/conformance.sh).

```sh
cargo fmt --all -- --check
cargo clippy --locked -p pbrs --lib --test repeated_storage --test runtime -- -D warnings
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test differential_binary --test google_shared --test codegen_compat
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --lib --no-default-features --features alloc-only --target thumbv7em-none-eabi
cargo test --locked -p pbrs --doc
RUSTDOCFLAGS='-D warnings' cargo doc --locked -p pbrs --no-deps
cargo deny --offline --locked --workspace check
./scripts/conformance.sh
bash scripts/test-rust-out-shared.sh --offline
```

On the checked source, stable Rust passed 384 library and integration
tests in the listed set. Rust 1.85 passed 322 in the smaller set.
The [Google report](conformance.json) covers Edition 2023 and earlier.
Each required pass and the recommended pass completed 5,631 binary/JSON
and 909 text cases. The upstream entry point passed 248 tests across
19 Google suites and one local suite with its documented exclusions.
The bare-metal target was compile-checked. The offline dependency check
used a local advisory snapshot and reported duplicate versions of
`hashbrown` and `syn`. No new unsafe code, dependencies or CI jobs.
No Miri, independent user study or dedicated-host comparison here.

## Capture new data

Use a full checkout on Linux. This run used a shared x86-64 AMD EPYC
9V74, Rust 1.100.0 with ThinLTO and one codegen unit, Python 3.12,
protoc 35.1, GNU patch and Valgrind 3.24. The script starts on the
highest allowed logical CPU. Choose another for the repeat, here 2. The [build script](build.sh)
reuses the previous [workload and source digest](../packed-split-growth-20261213/build.sh)
with the runtime pinned to [`7182f55`](https://github.com/mingley/pure-protobuf/commit/7182f5597e9c19cdf710610a3eb0cdcd76ab544e).
It applies each patch in an exported copy of that revision. The two
validation patches include early versions of the scalar test. Applying
them to a checkout that already has the test would duplicate it.

```sh
set -eu
study="$PWD/docs/evidence/packed-first-allocation-20261213"
work=$(mktemp -d)
cd "$work"
bash "$study/build.sh" base
bash "$study/build.sh" trial
cd trial
python3.12 -B "$study/../packed-getter-20261213/sweep.py" --capture
python3.12 -B "$study/../packed-split-growth-20261213/generated.py" --capture 2
```

### Repeat the validation measurements

Replay the [whole-payload run](validation/generated/paired.json)
and the slower case with its neighbors from the checkout.

```sh
study=docs/evidence/packed-first-allocation-20261213
python3 -B "$study/validation.py"
python3 -B "$study/controls.py"
```

For new samples, use the same tools and CPU rules as the
[allocation comparison](#capture-new-data). Each validation patch gets
a clean baseline. Use `validate` for the first patch and `tail` for
the second.

```sh
set -eu
study="$PWD/docs/evidence/packed-first-allocation-20261213"
for variant in validate tail; do
  (
    work=$(mktemp -d)
    cd "$work"
    bash "$study/build.sh" base
    bash "$study/profile-short.sh" base
    bash "$study/build.sh" "$variant"
    cd trial
    bash "$study/profile-short.sh" trial
    if [ "$variant" = tail ]; then exit 0; fi
    python3.12 -B "$study/../packed-getter-20261213/sweep.py" --capture
    python3.12 -B "$study/validation.py" --capture 2
    python3.12 -B "$study/controls.py" --capture 2
  )
done
```
