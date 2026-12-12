# Reading medium packed lists and appending an ID

**PK-04f · local dev-loop · December 11, 2026.** We kept the existing
decoder. Four reservation strategies improved some full reads, but all
missed the project's [non-regression rule](../../plan/world-class/README.md#scoreboard).
The [December 12 test commit](https://github.com/mingley/pure-protobuf/commit/11b9a142b19133c5e6460c3d323e259af68e98a8)
covers wire boundaries and a generated read, push, serialize and reparse.

For example, the shared capacity helper cut allocation calls from
**five to three** on a fresh full read of 16 negative IDs. It saved
about 17% of the CPU time on that input. It lost **all 32 pairs**
on 256 nine-byte IDs. **No speedup from these patches is in the crate.**
The tables show that experiment against `6e35505` and Prost, including
the losses.

- [Read and append results](#reading-and-appending-ids) include short,
  wide and mixed lists in the same generated field.
- [Controls](#checks-outside-the-target-size) distinguish a fresh read
  from parsing alone and reading a cached list.
- [Replay the samples](#replay-the-samples) before [the next experiment](#what-to-try-next).

## Why reserve space before decoding?

The [earlier size sweep](../packed-pairs-20261211/README.md#what-to-try-next)
found that reading 16 negative IDs cost more than reading 17. Each
negative `int64` takes ten bytes. With 160 bytes the current code grew a
vector in stages. With 170 bytes it reserved 32 slots up front. In the
[baseline profile](profiles/base.svg), growing the output consumed 728
of 3,321 simulated instructions per full read of 16 negative IDs.

A valid packed list above 80 bytes must contain at least nine values.
Between 81 and 160 bytes, counting the bytes with bit 7 clear gives the
exact number of values for valid input. Each trial reused the decoder's
16-byte continuation mask. To cover the last 1–15 bytes, read the final
16-byte window and ignore the prefix that was already counted. The
count only sizes a fresh vector. Decoding still checks each value before
emitting it, including overflow in the tenth byte. The caller keeps any
existing capacity. The initial request stays capped at 128 elements.
Above 160 bytes, the decoder keeps the existing constant-time estimate.

## Why leave an extra slot?

Consider nine one-byte IDs followed by eight ten-byte IDs. The current
decoder grew the vector to 18 slots. The [exact-count trial](count.patch)
reserved just 17. Reading went from 152 to 130 ns, but appending an ID
then required another allocation. Reading and appending together went from
168 to 182 ns, losing all 16 CPU pairs. Requested bytes rose from 432
to 624. The same problem occurred at 23 IDs.

The cached getter also slowed in the exact-count trial, with paired
ratios of 0.905× and 0.823× despite an unchanged 484 simulated
instructions. This operation uses an already decoded list.

The [spare-slot trial](spare.patch) left room for one push under
the cap. It brought the 17-ID read and append down to 149 ns from
164 ns with 360 requested bytes. It lost ground
elsewhere. On 256 one-byte IDs the paired ratios were 0.9872× and
0.9870×. For 256 negative IDs, parse/drop ratios were 0.9873× and
0.9802× in the main consumer. The separate negative-ID executable
returned 1.0091×. The cached getter fell to 0.826× and 0.874× in the
main binary but reached 1.007× in the mixed-order executable.

The [capacity trial](capacity.patch) puts both estimates in one helper
shared across codecs. In the main time binary, `nm -SC` reports 1,745
bytes for the `int64` bulk decoder, down from 1,806, plus a new 300-byte
helper. For a full read of 16 negative IDs the [new profile](profiles/capacity.svg)
shows 274 simulated instructions in the helper and 2,852 overall.
At 256 nine-byte IDs it lost all 32 CPU pairs. The paired ratios were
0.9601× and 0.9674×. The five-byte case lost about 1.3% on both runs.
Unchanged inputs can be sensitive to the linked binary. The results do
not establish a single cause.

The [direct trial](direct.patch) keeps the constant-time calculation
inside the bulk decoder and uses `reserve_exact` for the bounded request.

In the direct trial, 16 negative IDs took 2,820 simulated instructions
and three allocation calls, but one-byte reads of 256 IDs fell to
0.9614× and 0.9524×. Nine-byte reads fell to 0.9705× and 0.9655×.
Two- and six-byte reads and the cached getter also regressed in both
runs. We stopped after those 23 controls. The unpaired sample in
[direct.json](profiles/direct.json) includes a 1,464 ns outlier.
The paired timings come from the CSV files in the [sample index](samples/runs.json).

The tables that follow use the **capacity trial** because it has the
complete size, order, mutation, boundary and independent controls.
The [1% limit](../../plan/world-class/README.md#scoreboard) applies
even when the target case improves by more than 2%. No trial qualifies.

## Reading and appending IDs

Each `read` parses a fresh owned message and sums the IDs. Each
`append` does the same, then pushes 99 and drops the modified message.
The [append consumer](append.rs) verifies the resulting wire bytes
against Prost 0.14.4 before timing. The read consumers also verify all
IDs and the round trip. Both libraries see the same input.

- `ones` and `pairs` use one- and two-byte values, `large` mixes five-
  to nine-byte values and `negative` uses ten-byte values. The number
  in a case name is the number of IDs.
- In the [mixed fixtures](shapes.patch), `front`, `middle` and `rear`
  put the one-byte values before, just after the first, or after all
  eight negative IDs. `alternating` starts with a short ID and alternates
  widths. At 23 IDs this means eleven negatives.

Times show median process CPU ns per operation. Ratios are medians of
paired times. Base/new compares the two pbrs builds. Prost/new uses the
faster of the two linked Prost times in each pair. Higher is better for
pbrs. Wins count pairs against the base. Ir counts simulated instructions.
Calls include reallocations. The final column shows Prost calls and bytes.

| Case | CPU ns | Base/new | Wins | Prost/new | Ir | Calls | Requested bytes | Prost calls / bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| readnegative8 | 138.7 → 141.9 | 0.99× | 6/16 | 0.57× | 2185 → 2185 | 4 → 4 | 304 → 304 | 2 / 96 |
| readnegative9 | 166.2 → 129.9 | 1.29× | 15/16 | 0.82× | 2657 → 2084 | 5 → 3 | 440 → 296 | 3 / 224 |
| readnegative12 | 181.9 → 146.0 | 1.24× | 15/16 | 0.84× | 2933 → 2409 | 5 → 3 | 472 → 352 | 3 / 224 |
| readnegative15 | 198.0 → 168.9 | 1.18× | 16/16 | 0.84× | 3238 → 2766 | 5 → 3 | 504 → 408 | 3 / 224 |
| readnegative16 | 204.1 → 169.5 | 1.21× | 16/16 | 0.88× | 3321 → 2852 | 5 → 3 | 512 → 424 | 3 / 224 |
| readnegative17 | 158.7 → 156.4 | 1.00× | 9/16 | 1.04× | 2686 → 2694 | 3 → 3 | 552 → 552 | 4 / 480 |
| readlarge12 | 218.2 → 174.8 | 1.25× | 16/16 | 0.64× | 3197 → 2626 | 5 → 3 | 440 → 320 | 3 / 224 |
| readlarge16 | 248.8 → 202.4 | 1.24× | 15/16 | 0.66× | 3578 → 3059 | 5 → 3 | 472 → 384 | 3 / 224 |
| readones80 | 144.6 → 144.0 | 0.99× | 8/16 | 1.74× | 2416 → 2416 | 6 → 6 | 2128 → 2128 | 6 / 2016 |
| readones81 | 145.1 → 104.1 | 1.38× | 16/16 | 2.45× | 2449 → 1646 | 6 → 3 | 2128 → 864 | 6 / 2016 |
| readones128 | 164.8 → 122.7 | 1.33× | 15/16 | 2.89× | 2764 → 1949 | 6 → 3 | 2176 → 1280 | 6 / 2016 |
| readpairs40 | 143.5 → 142.8 | 1.01× | 10/16 | 1.21× | 2439 → 2439 | 6 → 6 | 1168 → 1168 | 5 / 992 |
| readpairs41 | 148.2 → 105.7 | 1.38× | 16/16 | 1.65× | 2488 → 1682 | 6 → 3 | 1168 → 544 | 5 / 992 |
| readpairs64 | 170.1 → 122.6 | 1.36× | 16/16 | 1.87× | 2732 → 1981 | 6 → 3 | 1216 → 776 | 5 / 992 |
| readfront17 | 146.5 → 128.6 | 1.14× | 16/16 | 1.01× | 2429 → 2108 | 4 → 3 | 432 → 360 | 4 / 480 |
| readmiddle17 | 162.1 → 132.4 | 1.23× | 16/16 | 0.99× | 2711 → 2122 | 5 → 3 | 488 → 360 | 4 / 480 |
| readrear17 | 177.0 → 131.3 | 1.35× | 16/16 | 0.98× | 2955 → 2166 | 6 → 3 | 696 → 360 | 4 / 480 |
| readalternating17 | 207.6 → 165.8 | 1.25× | 16/16 | 0.78× | 3434 → 2603 | 6 → 3 | 696 → 360 | 4 / 480 |
| appendfront17 | 163.4 → 148.0 | 1.10× | 16/16 | 0.88× | 2505 → 2184 | 4 → 3 | 432 → 360 | 4 / 480 |
| appendmiddle17 | 176.3 → 147.4 | 1.20× | 16/16 | 0.89× | 2787 → 2198 | 5 → 3 | 488 → 360 | 4 / 480 |
| appendrear17 | 190.8 → 147.9 | 1.29× | 16/16 | 0.87× | 3031 → 2242 | 6 → 3 | 696 → 360 | 4 / 480 |
| appendalternating17 | 223.3 → 181.4 | 1.23× | 16/16 | 0.71× | 3510 → 2679 | 6 → 3 | 696 → 360 | 4 / 480 |
| appendnegative16 | 239.4 → 198.3 | 1.20× | 16/16 | 0.78× | 3610 → 2928 | 6 → 3 | 768 → 424 | 4 / 480 |
| appendones81 | 153.9 → 120.5 | 1.28× | 16/16 | 2.14× | 2525 → 1722 | 6 → 3 | 2128 → 864 | 6 / 2016 |
| appendpairs41 | 155.7 → 121.6 | 1.28× | 16/16 | 1.47× | 2564 → 1758 | 6 → 3 | 1168 → 544 | 5 / 992 |

Across the targeted sizes the capacity trial won 156 of 160 CPU
pairs against the base. It won 190 of 192 pairs across all 12
mixed-order cases, and all 288 pairs across 18 read-and-push cases.
The table shows every size plus selected order and append examples.
Replay the samples for the remaining cases. On 16 negative IDs, Prost
also made three calls and requested just 224 bytes.

The 80-byte controls appeared slower in the initial run. A repeat
with four times the iterations measured 0.998× for eight negative IDs
and 0.996× for 80 one-byte IDs. The 17-negative-ID and 40-pair controls
measured 1.001× and 1.012×. These did not show a repeatable slowdown
above 1%. The large-list controls did.

## Checks outside the target size

The table includes the 23 cases from the [paired decoder study](../packed-pairs-20261211/README.md).
The first four rows parse and drop the message. The fifth sums the
already decoded field. The remaining 18 include a fresh parse and
full read. Each pair of ratio columns gives the original timing run
and the longer repeat. The last column counts pairs in which pbrs took
at most a third of the faster Prost CPU time. No fresh full read reached
that mark consistently.

| Case | Base ns | Trial ns | Base/new | Longer | Prost/new | Longer | At 3× |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `parse1` | 56.2 | 57.1 | 0.99× | 0.98× | 0.41× | 0.41× | 0/32 |
| `parse256` | 77.1 | 77.1 | 1.00× | 0.99× | 8.26× | 8.33× | 32/32 |
| `negative256` | 207.9 | 207.2 | 1.00× | 0.99× | 7.40× | 7.39× | 32/32 |
| `large256` | 649.1 | 649.8 | 1.00× | 1.01× | 1.85× | 1.85× | 0/32 |
| `cachedlarge256` | 22.2 | 26.2 | 0.99× | 0.79× | 0.73× | 0.70× | 0/32 |
| `readnegative1` | 74.3 | 74.0 | 1.01× | 1.01× | 0.32× | 0.32× | 0/32 |
| `readnegative16` | 202.5 | 167.0 | 1.21× | 1.20× | 0.87× | 0.87× | 0/32 |
| `readnegative256` | 1,352.2 | 1,353.7 | 1.00× | 1.00× | 1.15× | 1.15× | 0/32 |
| `readparse256` | 221.5 | 221.4 | 1.00× | 1.00× | 2.97× | 2.95× | 8/32 |
| `readones256` | 206.0 | 206.5 | 1.00× | 1.00× | 3.00× | 3.02× | 18/32 |
| `readpairs256` | 270.4 | 268.0 | 1.00× | 0.99× | 2.58× | 2.61× | 1/32 |
| `readmixed256` | 574.3 | 568.0 | 1.01× | 1.00× | 1.19× | 1.18× | 0/32 |
| `readvaried256` | 975.2 | 977.4 | 1.00× | 1.00× | 0.85× | 0.85× | 0/32 |
| `readblend256` | 1,080.3 | 1,083.5 | 0.99× | 1.00× | 0.82× | 0.83× | 0/32 |
| `readrange256` | 1,686.4 | 1,666.4 | 1.01× | 1.01× | 0.69× | 0.69× | 0/32 |
| `readlarge2` | 85.4 | 84.9 | 1.00× | 1.00× | 0.32× | 0.32× | 0/32 |
| `readlarge16` | 243.4 | 197.9 | 1.24× | 1.22× | 0.66× | 0.66× | 0/32 |
| `readlarge256` | 2,022.7 | 2,027.6 | 1.00× | 1.00× | 0.61× | 0.61× | 0/32 |
| `readfive256` | 1,871.5 | 1,893.0 | 0.99× | 0.99× | 0.52× | 0.52× | 0/32 |
| `readsix256` | 2,117.1 | 2,119.8 | 1.00× | 0.99× | 0.53× | 0.53× | 0/32 |
| `readseven256` | 2,077.6 | 2,030.8 | 1.01× | 1.00× | 0.62× | 0.62× | 0/32 |
| `readeight256` | 1,518.5 | 1,515.6 | 0.99× | 1.00× | 0.88× | 0.89× | 0/32 |
| `readnine256` | 2,094.1 | 2,163.8 | 0.96× | 0.97× | 0.66× | 0.66× | 0/32 |

Five of 18 full reads beat the faster linked Prost in both runs by
median paired CPU time. None reached 3× in all 32 pairs. In the
separate [negative-ID consumer](../packed-pairs-20261211/negative.rs)
the base/trial ratios for 256 IDs were 1.045× for parse/drop and
1.010× for a full read. The mixed-order binary measured 1.006× and
1.010× respectively, with 0.982× on the cached list. The cached list
skips fresh reservation. Keep this measurement as a control.

## What to try next

Profile a fresh generated read that crosses two packed segments of the
same field. [Packed::append_wire](../../../src/packed.rs) validates the
new segment, then can force the previous one into a vector. Compare one
segment with two and eight at fixed total ID count, including a middle
unpacked value. Check parse/drop and first read separately. Require
identical decoded order, errors and reserialization with a reference
consumer. Count growth of existing storage before adding a hint.

Keep all 23 controls and test a second push as well as the first.
An extra slot helps only up to the cap. Retain the two binary layouts,
including the mixed-order consumer's cached and negative-ID controls.
Repeat on Arm before making portability claims.

## Replay the samples

Run the following at the repository root with Python 3.10 or newer.
Set `trial` to `capacity`, `count`, `spare` or `direct`. Only `capacity`
includes the longer boundary check. We stopped `direct` after the two
23-case captures.

```sh
proof=docs/evidence/packed-reserve-20261211
pairs=docs/evidence/packed-pairs-20261211
report=docs/evidence/packed-wide-reads-20261211/measure_reads.py
trial=capacity
run=$proof/samples/$trial
python3 -B "$report" "$run-main.csv.gz"
python3 -B "$report" --long "$run-long.csv.gz"
if [ "$trial" != direct ]; then
    python3 -B "$pairs/sizes.py" "$run-sizes.csv.gz"
    python3 -B "$proof/shapes.py" "$run-shapes.csv.gz"
    python3 -B "$proof/shapes.py" --append "$run-append.csv.gz"
    python3 -B "$pairs/negative.py" "$run-negative.csv.gz"
    python3 -B "$proof/shapes.py" --controls "$run-controls.csv.gz"
fi
if [ "$trial" = capacity ]; then
    python3 -B "$proof/shapes.py" --boundary "$run-boundary.csv.gz"
fi
```

## Rebuild the binaries

Use Linux with Rust 1.100.0, protoc 35.1, GNU patch, Python 3.10+ and
Valgrind 3.24.0 with Callgrind. Choose a fresh directory. With cached
dependencies you can set `CARGO_NET_OFFLINE=true`.

```sh
bash docs/evidence/packed-reserve-20261211/replay.sh capacity /tmp/pbrs-reserve
```

The [script](replay.sh) extracts `6e35505f08495239992eeb667d3cb92ecef12630`
and applies one runtime patch, `capacity`, `spare`, `count` or `direct`.
It checks the source hashes of four consumers and builds the
[locked proof crate](../../../tests/proof/codec_benchmark/Cargo.toml)
with thin LTO and one codegen unit. For the [measurement harness](../packed-construction-20261211/measure.py),
each binary contains both implementations. Each capture uses 2,048
warmups per measurement, 16 timing blocks, deterministic case shuffles
and alternating build and peer order. The extended run uses four times
as many iterations per block.

A separate build counts allocations and reallocations, adding the full
requested size each time. These are cumulative bytes. A reallocation
may grow in place. Callgrind instruction counts subtract the 500-operation
window from the 1,000-operation window and divide by 500. The
[baseline](profiles/base.json) and [candidate](profiles/capacity.json)
profiles use the longer window. Use the CSV files for paired timings.
See the [binary hashes and cgroup counters](samples/runs.json).

The host ran Linux 6.18.64 on AMD EPYC 9V74, logical CPU 4. No capture
recorded cgroup throttling. These local measurements cover one host and
one generated field. They do not measure RPC throughput, tail latency
or the direct Google kernel comparisons.

## Compatibility checks

```sh
cargo fmt --all -- --check
cargo test --locked -p pbrs --lib --test runtime --test google_shared --test fuzz_parse
cargo clippy --locked -p pbrs --lib --test runtime -- -D warnings
./scripts/test-rust-out-shared.sh --offline
cargo +1.85.0 test --locked -p pbrs --lib --test runtime
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
PBRS_VARINT_BULK_N=1000000 cargo test --locked -p pbrs --lib bulk_varint_differential_campaign -- --nocapture
```

The committed tests and unchanged runtime passed 275 focused tests on
stable, 236 MSRV tests and 17,843,009 differential inputs. The
[generated mutation test](../../../tests/runtime.rs) checks both orders
near 80 bytes and a round trip after mutation. The original generated
consumer passed 248 tests across 19 upstream suites and a local suite.
Five file exclusions and two scoped exclusions remain. The embedded target was compile-only. No new unsafe code was
added. Miri, Arm execution and release qualification were outside this run.

The [conformance report](conformance.json) uses the native debug
binary at `11b9a14` and a cached Google v35.1 runner with SHA-256
`a6a7e83b92d0bd8b32112268ef84e9a7431191acaf28576fc5aa2e7922fa2157`.
Both required runs and the recommended run each passed 5,631 binary/JSON
and 909 text cases through Edition 2023 with zero skips. The
[release conformance script](../../../scripts/conformance.sh) builds
a fresh runner.
