# Reading packed and unpacked integers in the same field

> **Historical snapshot.** PK-04j changed tag acceptance in `28f0cbf`.
> Use the [current comparison](../bounded-tags-20261212/README.md#compare-against-google-and-prost)
> on newer checkouts. The results below describe the earlier strict parser.

**PK-04h · December 12, 2026 · local dev-loop.** A repeated integer
field can arrive as one packed block, as separate values, or as a mix
of the two. The [protobuf encoding guide](https://protobuf.dev/programming-guides/encoding/#packed)
requires parsers to handle both wire forms. For example, each of these
encodes IDs 1 and 7 in field 1.

| Hex bytes | What the parser sees |
| --- | --- |
| `0a 02 01 07` | Two IDs in one packed block |
| `08 01 08 07` | Two separate IDs |
| `08 01 0a 01 07` | One separate ID followed by a packed block |

**What ships.** The [consumer tests](https://github.com/mingley/pure-protobuf/commit/18d81da18993c2cb19652472bda1971e61b86ab0)
check ordering, serialized bytes and errors. They expose one difference
from Prost and Google on non-minimal field tags. The generator stays
unchanged. Both experiments reduced allocation on mixed reads and both
slowed other cases. Even the stronger trial read 256 mixed IDs at
0.80× Prost in each capture.

- [Check compatibility](#check-compatibility) against three independent peers
- [Compare reads and writes](#which-operation-matches-your-code) with Prost
- [Reproduce the measurements](#replay-the-measurements) or [take the next task](#next-experiment)

## Check compatibility

Run the [generated Rust comparison](../../../tests/proof/codec_benchmark/tests/repeated_wire.rs)
and the [multi-byte tag consumer](../../../tests/proof/repeated_tag/src/main.rs)
from the repository root.

```sh
cargo test --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml --test repeated_wire
cargo run --locked --manifest-path tests/proof/repeated_tag/Cargo.toml
```

The first command generates [the same schema](../../../proto/codec_cases.proto)
with pbrs and Prost 0.14.4. The second checks two fields whose unpacked
tags begin with the same byte, `e0 04` and `e0 05`. Their values must
stay separate when the encoding switches. It also compares errors,
cursor position and partial state with the decoder loop for single-byte
tags.

All four implementations received the [same ten inputs](../../../tests/proof/codec_benchmark/tests/repeated_wire.tsv).
Every accepted message yielded IDs 1 and 7. For pbrs, Prost and Python
upb we also checked reserialization as `0a 02 01 07`. The protoc command
checks decoded text.

| Input | pbrs | Prost | protoc 35.1 | Python upb 7.35.1 |
| --- | --- | --- | --- | --- |
| Packed, unpacked, and both mixed orders | Accept | Accept | Accept | Accept |
| Overlong **value** `87 00` for 7 | Accept | Accept | Accept | Accept |
| Overlong **tag** `88 00` or `8a 00` for field 1 | Reject | Accept | Accept | Accept |
| Truncated tag, scalar or packed value | Reject | Reject | Reject | Reject |

The [pbrs tag decoder](../../../src/wire.rs) checks for minimal tag
encodings. This peer difference needs a separate compatibility decision.
The two performance trials keep the same tag decoder. To check the
Google implementations, use `protoc` 35.1 and Python 3.12 with the upb
wheel. The [peer script](tag_peers.py) verifies both versions and the
active backend.

```sh
work=$(mktemp -d)
python3 -m pip install --only-binary=:all: --target "$work" protobuf==7.35.1
PYTHONPATH="$work" python3 -B docs/evidence/packed-unpacked-20261212/tag_peers.py
```

The [native conformance result](conformance.json) for `18d81da` covers
Edition 2023 and earlier. Each of two required runs and one recommended
run passed 5,631 binary and JSON cases plus 909 text cases with zero
skips. These runs use the local debug binary and the v35.1 runner.
The ten inputs above cover a peer difference that remains visible even
with a passing suite.

## Why an isolated ID can waste memory

After the first unpacked value, the [generator](../../../src/codegen/parse.rs)
uses a third of the remaining message length as a guess for how many
more values will follow. A different field or packed block can make
the guess much too large. In the 256-ID mixed read, skipping the
unnecessary growth saves 4,096 requested bytes. Appending two IDs later
needs the capacity after all, so that saving disappears for the append
operation.

Both experimental patches use the existing wire encoder at generation
time to produce the complete canonical tag. The parser checks whether the
next bytes start with it. The [first patch](guard.patch) keeps the first
push in place and guards only the following reserve. The
[second patch](before.patch) reads the first value, reserves space for
it and the estimated run if another tag matches, then pushes. This
avoids the first small allocation on a new unpacked run. Two adjacent
values before a large unrelated field can still trigger an overestimate.

### Why both patches are on hold

We required at least 2% fewer instructions or allocation calls on the
target and [no repeatable primary loss above 1%](../../plan/world-class/README.md#scoreboard).
Each row below lost CPU time in both captures. Ratios divide base time
by trial time. Both the CPU and elapsed ratios fell below the limit.

| Trial | Control | First | Longer repeat |
| --- | --- | ---: | ---: |
| guard | parseunpacked16 | 0.975× | 0.985× |
| guard | parseunpacked256 | 0.959× | 0.983× |
| guard | readunpacked256 | 0.944× | 0.974× |
| guard | readlarge16 | 0.982× | 0.986× |
| guard | cachedlarge256 | 0.860× | 0.892× |
| before | parsesingle16 | 0.986× | 0.974× |
| before | appendsingle16 | 0.975× | 0.986× |
| before | parse256 | 0.960× | 0.973× |
| before | readones256 | 0.988× | 0.986× |
| before | readnegative1 | 0.987× | 0.981× |

The second executable's fully packed cases do not execute the new
reserve branch. The observed slowdowns in those cases have no established
cause. Repeating samples from one link tests that binary's behavior.
It does not separate code layout from an algorithmic cost.

## Which operation matches your code?

The table covers the **before** experiment. Each row parses the same
16 or 256 signed integers from a borrowed slice into an owned message.

- **single** sends one packed block. **mixed** and **pair** put one
  or two separate IDs between two packed blocks. **unpacked** sends
  a separate tag for every ID.
- **parse** drops the result without reading the field. It can leave
  a single packed block lazy. **read** also sums every ID. **append**
  does the same read and pushes two more IDs before dropping the message.

Base and trial times are initial median process CPU nanoseconds per
operation. Ratios are medians of paired CPU times. Wins count faster
pbrs trial samples against base across both captures. Prost/trial uses
the faster Prost time in each block. A ratio above one favors the
trial. Calls and requested bytes show base/trial per operation.
Ir saved is the percentage reduction in simulated instructions.

| Case | Base ns | Trial ns | Base/trial | Longer | Wins | Prost/trial | Longer | Calls | Bytes | Ir saved |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `parsesingle16` | 69.9 | 71.8 | 0.986× | 0.974× | 5/32 | 1.46× | 1.47× | 2/2 | 184/184 | 0.13% |
| `parsemixed16` | 251.8 | 233.3 | 1.085× | 1.112× | 30/32 | 0.48× | 0.49× | 7/6 | 768/512 | 7.52% |
| `parsepair16` | 251.4 | 230.9 | 1.084× | 1.081× | 32/32 | 0.49× | 0.49× | 7/6 | 768/536 | 5.67% |
| `parseunpacked16` | 154.1 | 128.3 | 1.188× | 1.201× | 32/32 | 0.96× | 0.97× | 3/2 | 328/296 | 19.32% |
| `parsesingle256` | 369.8 | 361.2 | 1.030× | 1.022× | 25/32 | 2.54× | 2.52× | 2/2 | 1064/1064 | 0.03% |
| `parsemixed256` | 1,182.1 | 1,152.5 | 1.020× | 1.013× | 27/32 | 0.80× | 0.80× | 7/6 | 8856/4760 | 1.52% |
| `parsepair256` | 1,208.6 | 1,179.3 | 1.023× | 1.018× | 24/32 | 0.78× | 0.78× | 7/6 | 8856/5016 | 2.93% |
| `parseunpacked256` | 1,344.2 | 1,312.9 | 1.022× | 1.020× | 23/32 | 1.01× | 1.01× | 3/2 | 3328/3296 | 0.96% |
| `readsingle16` | 168.0 | 165.8 | 1.022× | 1.014× | 24/32 | 0.65× | 0.65× | 5/5 | 408/408 | 0.04% |
| `readmixed16` | 240.5 | 217.5 | 1.095× | 1.111× | 32/32 | 0.52× | 0.53× | 7/6 | 768/512 | 7.39% |
| `readpair16` | 235.8 | 217.4 | 1.086× | 1.078× | 30/32 | 0.53× | 0.53× | 7/6 | 768/536 | 5.57% |
| `readunpacked16` | 152.4 | 126.2 | 1.208× | 1.189× | 32/32 | 0.99× | 1.00× | 3/2 | 328/296 | 18.87% |
| `readsingle256` | 1,086.2 | 1,075.0 | 1.003× | 1.001× | 20/32 | 0.87× | 0.86× | 4/4 | 4136/4136 | 0.01% |
| `readmixed256` | 1,182.7 | 1,182.2 | 1.002× | 1.009× | 20/32 | 0.80× | 0.80× | 7/6 | 8856/4760 | 1.48% |
| `readpair256` | 1,203.5 | 1,191.9 | 1.009× | 1.004× | 23/32 | 0.79× | 0.79× | 7/6 | 8856/5016 | 2.86% |
| `readunpacked256` | 1,354.9 | 1,331.3 | 1.002× | 0.993× | 15/32 | 0.99× | 0.99× | 3/2 | 3328/3296 | 0.94% |
| `appendsingle16` | 196.9 | 199.6 | 0.975× | 0.986× | 6/32 | 0.62× | 0.62× | 6/6 | 664/664 | 0.03% |
| `appendmixed16` | 258.9 | 254.8 | 1.031× | 1.044× | 26/32 | 0.52× | 0.53× | 7/7 | 768/768 | 1.52% |
| `appendpair16` | 260.2 | 243.1 | 1.060× | 1.057× | 30/32 | 0.54× | 0.54× | 7/6 | 768/536 | 5.37% |
| `appendunpacked16` | 167.8 | 141.6 | 1.188× | 1.183× | 31/32 | 1.03× | 1.03× | 3/2 | 328/296 | 17.95% |
| `appendsingle256` | 1,126.1 | 1,101.8 | 1.018× | 1.012× | 25/32 | 0.87× | 0.86× | 5/5 | 8232/8232 | 0.01% |
| `appendmixed256` | 1,193.3 | 1,185.4 | 1.011× | 1.007× | 26/32 | 0.80× | 0.80× | 7/7 | 8856/8856 | 0.31% |
| `appendpair256` | 1,234.3 | 1,200.2 | 1.017× | 1.020× | 27/32 | 0.79× | 0.79× | 7/6 | 8856/5016 | 2.84% |
| `appendunpacked256` | 1,387.6 | 1,339.4 | 1.028× | 1.040× | 29/32 | 0.99× | 0.99× | 3/2 | 3328/3296 | 0.94% |

## Next experiment

Isolate the cold unpacked path from the one-block packed parser. Test
independent release links of the unchanged base and candidate under
the same flags. Keep all 24 layouts and operations and the 23 controls,
including the cached getter. Before accepting a reserve policy, add
a short run followed by a large unrelated field and a multi-byte
field-number workload. Measure requested bytes after a subsequent
append as well as after a read.

Use planner card `PK-04i` for the overlong-tag question. Compare generated C++,
direct upb and the Rust paths for known, unknown and extension fields.
Include malformed and truncated inputs, and review the existing
[typed-extension behavior](../../../tests/fixtures/edition2024/typed_int32_consumer.rs)
before deciding whether the strict policy should change.

## Replay the measurements

For the archived results you need only Python 3.10 or newer. Set `trial=guard`
for the first proposal. The first two commands after `run` cover the
24 mixed-layout cases. The last two cover 23 independent controls.

```sh
proof=docs/evidence/packed-unpacked-20261212
controls=docs/evidence/packed-wide-reads-20261211/measure_reads.py
trial=before
run=$proof/samples/$trial
python3 -B "$proof/segments.py" "$run-segments.csv.gz"
python3 -B "$proof/segments.py" "$run-extended.csv.gz" --long
python3 -B "$controls" "$run-main.csv.gz"
python3 -B "$controls" "$run-long.csv.gz" --long
```

To regenerate the two Rust bindings and check values without timing them,
run the [replay script](replay.sh) in `verify` mode. For measurements use
`guard` or `before` and a fresh output directory. Use Linux, Rust 1.100.0,
protoc 35.1 and GNU patch. Measurements also require Valgrind 3.24.0 with
Callgrind. The script expects a local copy of the [base commit](https://github.com/mingley/pure-protobuf/commit/ac8f1301c9036f57c059fc774908e86ac7d06f4e).

```sh
out=$(mktemp -d)
bash docs/evidence/packed-unpacked-20261212/replay.sh verify "$out/verify"
bash docs/evidence/packed-unpacked-20261212/replay.sh before "$out/trial"
```

We built the [locked consumer](../../../tests/proof/codec_benchmark/Cargo.toml)
with thin LTO and one codegen unit. The [driver](segments.rs) checks both
libraries' values, canonical bytes and bytes after each push. It checks
that a later field cannot complete a truncated varint in a packed run.
These checks run outside the timing window. Timing uses valid messages
with minimal tags. The overlong-tag results above limit any claim of
equivalent validation across all inputs.

The [harness](../packed-construction-20261211/measure.py) warms up with
2,048 operations per sample and alternates library and build order. Each
capture has 16 shuffled blocks. The repeat uses four times the iterations
per block. A separate build counts calls to allocate or reallocate.
Requested bytes include the full size of each request, even when a buffer
can grow in place. Instruction counts subtract the 500-operation
Callgrind window from the 1,000-operation window and divide by 500.
[Base](profiles/base.svg), [guard](profiles/guard.svg) and
[before](profiles/before.svg) profiles show the longer window for the
16-ID mixed read. The CSVs contain the paired timings.

All measurements used logical CPU 4 on one x86-64 AMD EPYC 9V74 Linux
host. [Capture metadata](samples/runs.json) records binary hashes and
cgroup counters. No capture recorded throttling. The results cover one
generated message shape. They cannot establish a 3× binding win, kernel
performance against C or C++, or client or server performance.
