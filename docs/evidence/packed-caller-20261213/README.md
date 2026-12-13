# Does moving the packed tail check out of the loop help?

**Keep the current decoder.** In this local dev-loop comparison
(PK-04ad, December 13, 2026), moving the check into the caller
removed the extra work per wide ID. The 48-byte target sped up
by about 1.10× on both CPUs but still lost to Prost. Five other
reads and one edit slowed by over 1% on both CPUs. The
[patch](trial.patch) stays here as an experiment.

## Run the checks

From the repository root, the Python commands check the saved measurements
with the standard library. The Rust tests exercise the public API.

```sh
study=docs/evidence/packed-caller-20261213
python3 -B "$study/compare_caller.py"
python3 -B "$study/calls.py"
cargo test --locked -p pbrs --test repeated_storage packed_wide
cargo test --locked -p pbrs --doc PackedCodec
```

### Where does one packed field end?

Pass each complete payload separately to [`PackedCodec::decode`](../../../src/packed.rs).
The first payload in the [tests](../../../tests/repeated_storage.rs)
starts with a ten-byte `-1`. The following bytes are
`02 03 84 00 05 80 01`. The two bytes `84 00` encode 4, and
`80 01` encode 128. A second occurrence of `packed_int64` contains
just `01`.

| First payload length | Result from both Rust parsers, protoc 35.1 and Python upb 7.35.1 |
|---:|---|
| 15 bytes | -1, 2, 3, 4, 5, 1 |
| 16 bytes | Reject the message. The first payload ends in `80`. |
| 17 bytes | -1, 2, 3, 4, 5, 128, 1 |

The generated `TestAllTypesProto3` parsers, `parse` and `parse_bytes`,
also wrote the same bytes as upb for both valid messages. The direct
codec kept the valid prefix on error. A fresh call with `[1]` appended
1 and never consumed the preceding `80`. All three lengths reused the
seven-slot destination without a new allocation.

The [test commit](https://github.com/mingley/pure-protobuf/commit/7a893f71ac92d9707df705f34c362e9c2ba8396e)
passed [Google v35.1 conformance](conformance.json) through Edition 2023.
For a separate sweep of 15 lengths, reads, edits and truncations, run
`python3 -B docs/evidence/packed-tail-20261213/check_peers.py` from
the repository root with protoc 35.1 and Python 3.12 with
`protobuf==7.35.1` and upb. Both the baseline and the trial passed
that sweep.

## From one check per field to several per read

The [previous helper](../packed-tail-20261213/README.md#why-long-inputs-matter)
changed the compiled bulk loop. Its overhead grew from 37 instructions
at 32 ten-byte IDs to 521 at 512. Calling the same helper from
`PackedCodec::decode` instead added [seven instructions](loop_cost.json)
at every size from 32 to 512 tested, for both nine- and ten-byte IDs.

One message can contain several packed occurrences. With
[16 mixed IDs](../packed-decode-20261211/inputs.patch) split into
[two fields](../packed-segments-20261212/segments.rs), the first
payload has 27 bytes. The bulk decoder consumes the first three
values (1, 10 and 2 bytes). The five remaining values take 1, 1, 10,
1 and 1 bytes. The first byte looks promising, but the helper must
return to scalar decoding when it sees the ten-byte value.

The [Callgrind traces](calls.json) count calls per full read over 1,000
iterations, with warmup outside the measured window. [Replay](calls.py)
checks the executable hash and exact instruction totals against the
original [batch samples](paired.csv.gz).

| Shared IDs | Fields | Bulk calls | Helper calls | Extra instructions per read |
|---:|---:|---:|---:|---:|
| 16 | 1 | 1 | 0 | 7 |
| 16 | 2 | 2 | 1 | 44 |
| 16 | 8 | 0 | 0 | -8 |
| 256 | 1 | 1 | 0 | 7 |
| 256 | 2 | 2 | 0 | 14 |
| 256 | 8 | 8 | 4 | 176 |

These shared reads saved no allocations. Eight fields with 16 IDs
skip the bulk decoder entirely. Even there the full operation's
instruction count changed slightly. Treat timings with care.

## Matched generated reads against Prost 0.14.4

The [baseline](https://github.com/mingley/pure-protobuf/commit/48b0aac8731dc41adc81e83c9d52cad4c9ddce46)
and trial both reached **3× on 2/48 full reads and 0/19 edits** on
both clocks and CPUs. Only the 256 one-byte and two-byte reads met
that threshold. Both builds lost to Prost on at least one clock in
each run for 31 reads and 16 edits. These are binding measurements
on one shared AMD EPYC 9V74.

The largest gap was `readfront40`, four negative IDs with no short
values at all. The current decoder ran at **0.52–0.54×** Prost on
both CPUs and clocks. At the other extreme, 256 two-byte IDs reached
**4.66–4.77×**. A one-byte tail check cannot improve either input
by batching the final values.

Both peers parse the same bytes, sum every ID and drop the message.
Edits also push 99. The [consumer](../packed-getter-20261213/getter.rs)
checks values, re-encoding, edits and invalid input. `share` includes
a cloned `Bytes` on both sides. `slice` uses a borrowed slice. `rear`
and `front` take a payload byte count, with the short IDs last and
first respectively. Other suffixes count IDs.

Each time cell shows median paired CPU time ratios on CPU 4 / CPU 2.
Above one favors the denominator. Each run alternates order over
16 blocks, taking the faster of the two linked Prost builds per
block and clock. The [repeat](long.csv.gz) uses four times the
iterations. Instructions are Callgrind estimates per operation from
the difference between 500 and 1,000 iterations.

| Case | Prost / current | Current / trial | Prost / trial | Current → trial instructions |
|---|---:|---:|---:|---:|
| `readfront40` | 0.523 / 0.535 | 1.016 / 0.992 | 0.536 / 0.531 | 1,379 → 1,386 |
| `readrear45` | 0.737 / 0.735 | 0.984 / 1.007 | 0.731 / 0.736 | 2,265 → 2,272 |
| `readrear46` | 0.764 / 0.759 | 1.084 / 1.087 | 0.834 / 0.815 | 2,254 → 2,051 |
| `readrear48` | 0.810 / 0.799 | 1.102 / 1.100 | 0.905 / 0.867 | 2,298 → 2,054 |
| `readrear49` | 0.833 / 0.828 | 1.104 / 1.091 | 0.924 / 0.896 | 2,329 → 2,078 |
| `appendrear48` | 0.750 / 0.730 | 1.079 / 1.071 | 0.793 / 0.770 | 2,374 → 2,130 |
| `readrear55` | 0.754 / 0.759 | 0.976 / 0.984 | 0.737 / 0.752 | 2,360 → 2,367 |
| `appendrear56` | 0.746 / 0.728 | 0.987 / 0.971 | 0.744 / 0.707 | 2,427 → 2,425 |
| `readfront41` | 0.659 / 0.650 | 0.989 / 0.984 | 0.653 / 0.643 | 1,866 → 1,873 |
| `sharesingle16` | 0.665 / 0.662 | 1.003 / 1.010 | 0.660 / 0.665 | 2,707 → 2,714 |
| `sharesplit16` | 0.644 / 0.638 | 0.983 / 0.978 | 0.631 / 0.632 | 2,966 → 3,010 |
| `sharesplit256` | 1.431 / 1.381 | 0.979 / 0.988 | 1.383 / 1.388 | 16,119 → 16,133 |
| `shareeight16` | 0.602 / 0.620 | 1.012 / 0.978 | 0.607 / 0.603 | 4,181 → 4,173 |
| `shareeight256` | 1.099 / 1.114 | 0.973 / 0.987 | 1.074 / 1.100 | 19,935 → 20,111 |
| `slicesplit16` | 0.648 / 0.646 | 1.010 / 1.021 | 0.648 / 0.659 | 3,054 → 3,098 |
| `readnegative256` | 1.294 / 1.305 | 0.998 / 1.016 | 1.288 / 1.319 | 25,930 → 25,937 |
| `readnine256` | 0.867 / 0.869 | 1.008 / 1.004 | 0.873 / 0.871 | 37,965 → 37,972 |
| `readones256` | 4.172 / 4.042 | 0.972 / 1.005 | 4.021 / 4.073 | 3,461 → 3,464 |
| `readpairs256` | 4.717 / 4.665 | 1.009 / 1.006 | 4.685 / 4.674 | 4,829 → 4,832 |

The five repeated slowdowns were `sharesplit16`, `sharesplit256`,
`shareeight256`, `readfront41` and `readrear55`. The edit was
`appendrear56`. The cached-read control also slowed with identical
instruction counts. Unchanged Prost timings moved by over 2% for
23 and 18 reads respectively. Both [CPU 4](paired.json) and
[CPU 2](long.json) recorded zero throttle events. The traces show
extra work, but they cannot attribute every timing shift to the patch.

Only 8 of [168 allocation cases](allocations.json) saved a request,
all 46–49 bytes with wide IDs first. No case increased. The
[48-byte read](profiles/readrear48/base-1000.svg) requested 392 bytes
in five calls, the [trial](profiles/readrear48/trial-1000.svg) 328 in
four, and Prost 224 in three. Reallocation counts the full new layout.
The [owner checks](owners.json) retained the same 1,024-byte input and
released the 1,025- and 65,536-byte inputs on parse in both pbrs builds.

### Latency on four wide and eight short IDs

Warm p50 / p99 in nanoseconds on [CPU 4](paired-tails.json.gz) and
[CPU 2](long-tails.json.gz). Each cell covers 16 blocks of 1,024
individual operations including clock overhead of 20 / 31 ns.

| Operation | Current | Trial | Prost in current build | Prost in trial build |
|---|---:|---:|---:|---:|
| Read, CPU 4 | 140 / 180 | 130 / 161 | 120 / 211 | 120 / 131 |
| Read, CPU 2 | 150 / 180 | 130 / 160 | 120 / 131 | 120 / 131 |
| Read and push, CPU 4 | 160 / 220 | 141 / 191 | 130 / 151 | 121 / 151 |
| Read and push, CPU 2 | 160 / 210 | 140 / 171 | 121 / 150 | 121 / 150 |

## Next experiment

Leave tail batching aside. For 16 IDs in eight fields, the baseline
took 4,181 instructions and reached just 0.60–0.62× Prost on shared
input without a single bulk call. The [earlier stage measurements](../packed-handles-20261213/README.md)
put most of that cost in parsing. Compare the second, third and eighth
`Packed::append_bytes` calls with a vector that already holds decoded
IDs. Count the cost of taking and replacing the vector in
[`take_vec`](../../../src/packed.rs). Check validation errors,
[custom decoder errors and panics](../../../src/packed/wire_tests.rs),
cache invalidation and owner release before changing the merge path.

## Rebuild from source

Use Linux x86-64, Rust 1.100.0, Python 3.12, Valgrind 3.24.0, GNU patch,
protoc 35.1 and a clone with the pinned history. Start in the repository
root. Choose an allowed second CPU below the highest one. This run used 2.

```bash
set -euo pipefail
study="$PWD/docs/evidence/packed-caller-20261213"
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
cd "$(mktemp -d)"
bash "$study/rebuild.sh" base
bash "$study/rebuild.sh" trial
python3 -B "$study/compare_caller.py" --capture-loop
cd trial
python3 -B "$study/../packed-getter-20261213/sweep.py" --capture
python3 -B "$study/compare_caller.py" --capture 2
python3 -B "$study/calls.py" --capture
```
