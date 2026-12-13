# Can one packed ID keep a large message alive?

**PK-04w · dev-loop.** A one-byte packed value kept a 64 KiB shared input
alive at [`79fc7ff`](https://github.com/mingley/pure-protobuf/commit/79fc7ffc1d30c18f5161853bd28da4764a9a3469).
At [`6f5a34b`](https://github.com/mingley/pure-protobuf/commit/6f5a34b28d7234afbea15b4a847485943bc63fd0),
the parser copies that byte. The caller can release the original input
while the message is still alive, even before reading the IDs.

If your input is already a shared `Bytes`, `parse_bytes` can save an
allocation. If you start with a borrowed slice, measure before converting
it. For 16 IDs in one field, reading the whole message took **151 ns of
CPU on a slice and 181 ns on shared input** in the first run. Creating
the shared buffer was outside the timer.

Run the generated [regression test](../../../tests/repeated_storage.rs)
or inspect the saved comparisons without rebuilding.

```sh
cargo test --locked -p pbrs --test repeated_storage small_packed_field_releases_large_shared_input
bash docs/evidence/packed-share-20261213/replay.sh
```

## When does the field copy?

[`Packed::append_wire`](../../../src/packed.rs) validates the bytes first.
When storing the first nonempty run for later decoding, it applies the
[existing sharing rule](../../../src/lazy.rs). It copies only if all
three conditions hold.

* The root shared input exceeds 1,024 bytes.
* The packed payload is smaller than 4,096 bytes.
* The payload occupies less than a quarter of that input.

Nested windows use the original input length. A `Bytes` supplied by the
caller can itself be a slice of a larger allocation. Private windows keep
their backing. Later runs merge immediately. Other fields or handles can
still retain the original input, even when this field pays for a copy.

The [owner probe](ownership.rs) uses `Bytes::from_owner` and checks whether
a weak reference to the original owner can still be upgraded. The fixture
overwrites the same scalar to vary the input length without retaining a
second field. Its last field contains a single packed ID with value 7.

| Input length | Before, after parse / after read | Fixed, after parse / after read | Prost after decode |
| ---: | --- | --- | --- |
| 1,024 | live / live | live / live | released |
| 1,025 | live / live | released / released | released |
| 65,536 | live / live | released / released | released |

Every owner was released after dropping the message. Both peers agreed
on the canonical bytes. These [results](owners.json) track strong owner
references. They cannot tell us process memory usage or allocator reuse.

At 1,025 bytes, pbrs went from three allocation requests totaling 360
bytes to four totaling 384, including decoding and dropping the message.
Callgrind recorded [16,993](profiles/frame1025/base-1000.svg) →
[17,220](profiles/frame1025/trial-1000.svg) simulated instructions per
read. At 1,024 bytes the count stayed at three requests for 360 bytes.
Prost requested 32 bytes once at either size.

## How fast are full reads?

Each operation parses a fresh owned message, sums all the signed 64-bit
IDs with wrapping arithmetic and drops the message. Both peers get the
same borrowed slice or clone the same pre-shared `Bytes` once **inside**
the timer. The first conversion to shared storage happens before timing.
One, two or eight packed fields carry the same sequence of short and
negative IDs. The [consumer](ownership.rs) checks values, canonical bytes
and rejection of a truncated varint before measuring.

The table gives **Prost 0.14.4 CPU time divided by fixed pbrs CPU time**.
Each pair shows CPUs 4 and 2. Above one favors pbrs. Each value is the
median of 16 block ratios against the faster of the two linked Prost
controls in each block. The allocation columns count requests and
requested bytes per complete read, including reallocations.

| IDs | Fields | Slice | Shared | Slice requests / bytes | Shared requests / bytes | Prost requests / bytes |
| ---: | ---: | --- | --- | --- | --- | --- |
| 16 | 1 | 0.81 / 0.82 | 0.66 / 0.66 | 5 / 408 | 4 / 328 | 3 / 224 |
| 16 | 2 | 0.66 / 0.66 | 0.65 / 0.64 | 5 / 408 | 4 / 328 | 3 / 224 |
| 16 | 8 | 0.58 / 0.58 | 0.62 / 0.63 | 5 / 424 | 4 / 328 | 3 / 224 |
| 256 | 1 | 1.48 / 1.48 | 1.46 / 1.46 | 4 / 4,136 | 3 / 3,176 | 7 / 4,064 |
| 256 | 2 | 1.45 / 1.46 | 1.38 / 1.40 | 5 / 4,656 | 4 / 3,688 | 7 / 4,064 |
| 256 | 8 | 1.17 / 1.13 | 1.08 / 1.11 | 9 / 5,144 | 8 / 4,168 | 7 / 4,064 |

**None of 14 cases reached 3×** on CPU and elapsed time in both runs.
All six 16-ID cases lost. The two additional frame-size controls measured
2.66–2.70× CPU against Prost. Most of their work is overwriting a scalar.

Four cases slowed by over 1% versus the previous pbrs in both runs on
at least one clock. They were all three 256-ID slice layouts and the
eight-field shared layout at 256 IDs. The unchanged Prost control moved
by over 2% in 10/14 and 11/14 cases. Even the single-field slice path
with identical instruction counts slowed. This limits attribution.
The shared one-field profiles [before](profiles/sharesingle256/base-1000.svg)
and [after](profiles/sharesingle256/trial-1000.svg) show 31 more simulated
instructions per read. The reason to keep the change is the verified
release of large inputs.

### Tail latency

Each cell gives p50 / p99 in ns for 256 IDs. Nearest-rank percentiles
cover 16,384 individual warm reads per cell. They include clock overhead
(20 / 31 ns for an empty operation on each CPU). The eight-field shared
p99 reverses between runs. Smaller inputs and the frame controls have
batch measurements only.

| Input | Fields | pbrs CPU 4 | Prost CPU 4 | pbrs CPU 2 | Prost CPU 2 |
| --- | ---: | --- | --- | --- | --- |
| Slice | 1 | 851 / 941 | 1,322 / 2,294 | 851 / 1,422 | 1,302 / 1,402 |
| Slice | 2 | 902 / 1,051 | 1,342 / 3,475 | 911 / 981 | 1,342 / 1,443 |
| Slice | 8 | 1,162 / 1,272 | 1,402 / 1,503 | 1,162 / 1,372 | 1,392 / 1,542 |
| Shared | 1 | 861 / 902 | 1,172 / 1,292 | 861 / 1,032 | 1,172 / 1,362 |
| Shared | 2 | 892 / 1,002 | 1,172 / 2,063 | 901 / 1,562 | 1,182 / 1,321 |
| Shared | 8 | 1,152 / 1,372 | 1,222 / 3,395 | 1,162 / 1,633 | 1,242 / 1,372 |

## Compatibility checks

The generated 64 KiB test and the nested 1,025-byte window both failed
on the baseline. At `6f5a34b` the [boundary tests](../../../src/packed/wire_tests.rs)
also check private storage, the quarter-frame and 4 KiB cutoffs, and reuse
after a custom decoder fails. Google protobuf v35.1 [conformance](conformance.json)
passed through Edition 2023 with 5,631 binary/JSON and 909 text successes
per pass, zero skips and zero failures. All 20 shared Rust suites passed
(19 upstream and one local regression).

```sh
bash scripts/regen-generated.sh --check
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage \
  --test codegen_compat --test differential_binary --test google_shared
cargo +1.85.0 test --locked -p pbrs --lib --test repeated_storage --test runtime
cargo test --locked -p pbrs --no-default-features --test repeated_storage
cargo check --locked -p pbrs --no-default-features --features alloc-only --target thumbv7em-none-eabi
bash scripts/test-rust-out-shared.sh --offline
./scripts/conformance.sh
```

## Reproduce

Keep the two named commits available locally. Choose any allowed CPU
other than the highest one for `REPEAT_CPU`. We used a shared Linux
host with AMD EPYC 9V74, Rust 1.100.0, protoc 35.1, Python 3.12,
GNU patch and Valgrind 3.24.0.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/packed-share-20261213/replay.sh "$work/run"
```

The [builder](prepare.sh) extracts the baseline and checks the generated
[consumer hash](sources.sha256). Only `src/packed.rs` changes between
release builds with thin LTO and one codegen unit. The [driver](compare.py)
checks the binary hashes and CPU assignments against the batch data.

* [First run](paired.json) includes [batch results](paired.csv.gz),
  [individual reads](paired-tails.json.gz), separate allocation builds
  and Callgrind counts from 500 and 1,000 iterations.
* [Second run](long.json) uses the same executables on another CPU,
  with [four times as many operations per batch](long.csv.gz) and
  [fresh individual reads](long-tails.json.gz). Neither batch capture
  recorded cgroup throttling.

**Next experiment.** Separate the cost of cloning and dropping `Bytes`
from parsing and the first getter for 16 IDs. Use one and eight fields,
the [previous allocation trace](../packed-empty-20261213/README.md) and
an input-only control. Keep the matched full read as the decision metric
and retain the 256-ID and frame-size controls.
