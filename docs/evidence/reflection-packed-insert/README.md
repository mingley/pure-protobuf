# Faster reads for packed fields with DynamicMessage

For 256 packed IDs, `pbrs` CPU time fell from **4.58 to 3.75 µs**
per message. `prost-reflect` took **4.40 µs**. The new reader used
less CPU than both alternatives in all 12 comparisons on this input.
You get the change by updating the runtime. [Reuse the same descriptor
pool](../reflection-packed-read/README.md) to avoid compiling a field
table on every read.

**December 14, 2026 · local dev-loop · [`d0e8000`](https://github.com/mingley/pure-protobuf/commit/d0e800041cc4143de609e890b8817e4795a705b7).**
Of 17 dynamic reads, pbrs used less CPU than prost-reflect in every
block on **11**. The peer won all 12 blocks on empty, one ID, scalar and
nested messages. Results varied for 16 IDs and several fields.
No case reached a 3× CPU advantage.

## All 17 inputs

CPU times are medians of 12 batch averages in nanoseconds per message.
The p99 column gives the median of 12 sampled p99s in ns, pbrs first.
The last column is the median paired prost-reflect / new pbrs CPU ratio.
Above 1 favors pbrs. Rounding and pairing can change the order of close
results. [Print every metric](#repeat-the-measurements), including
elapsed time, p50, instruction counts and allocations.

| Input | Prior pbrs CPU | New pbrs CPU | prost-reflect CPU | p99, new / peer | CPU ratio |
| --- | ---: | ---: | ---: | ---: | ---: |
| Empty | 49 | 49 | 17 | 100/51 | 0.351× |
| One ID | 105 | 107 | 99 | 150/141 | 0.939× |
| 16 IDs | 428 | 381 | 382 | 421/416 | 0.993× |
| 256 packed IDs | 4579 | 3746 | 4399 | 3901/4687 | 1.174× |
| Two packed runs | 4580 | 3766 | 4446 | 3920/4607 | 1.184× |
| Packed then unpacked | 5340 | 4874 | 8556 | 5108/19740 | 1.748× |
| One tag per ID | 6156 | 6012 | 12555 | 6535/24932 | 2.083× |
| Mixed varint widths | 4771 | 3975 | 4551 | 4146/4958 | 1.144× |
| 256 negative ones | 5186 | 4457 | 4911 | 4802/5378 | 1.098× |
| Fixed32 | 4551 | 3725 | 4090 | 3881/4266 | 1.098× |
| Double | 4524 | 3704 | 4059 | 3911/4266 | 1.082× |
| Zigzag | 4548 | 3692 | 4476 | 3861/4772 | 1.211× |
| Bool | 4536 | 3726 | 4242 | 3906/4487 | 1.146× |
| Unpacked by schema | 6033 | 5927 | 13074 | 8388/26329 | 2.203× |
| Scalar and label | 180 | 177 | 155 | 220/201 | 0.869× |
| Several fields | 520 | 512 | 522 | 551/601 | 1.011× |
| Nested child | 410 | 392 | 369 | 451/421 | 0.935× |

The 256-ID CPU ratio ranged from 1.15× to 1.24× against the peer
and 1.20× to 1.27× against the earlier reader. The new reader had
lower p99 than the peer in every block on just two inputs, packed
then unpacked and one tag per ID. Small inputs and tails still need work.

## What changed in the reader?

[The earlier reader](../reflection-packed-read/README.md) looked up the
same field in a tree for every scalar. The hypothesis was that keeping the
vector for the rest of a packed run would save instructions on long
lists. The [new loop](../../../src/table.rs) decodes the first value
before obtaining the vector. An empty run creates no field. A bad tail
still returns an error and leaves completed values in a message being
merged. Enum values still take the per-element path so that unknown
closed-enum numbers go into the message’s unknown fields.

### Instruction profiles

On 256 packed IDs the [prior build](before/pbrs.svg) spent 15,873 of
52,208 instructions in `DynamicMessage::push`. In the
[new build](after/pbrs.svg), `push_repeated` accounts for 52 of 36,941.
That leaves scalar decoding at 12,416 instructions in both builds.
The figures count the instructions each function executes directly.

The change passed the local instruction and allocation gate for
reflection (A2/A13). Instructions fell 10.5–31.1% across the ten
target cases with multiple packed values, including the hybrid input.
The largest increase was 0.49% on one ID. In the first two trials that
case rose by 1.48% and 1.06%, outside the 1% limit. Exiting the loop
as soon as the first value fills the payload kept the single-ID path
short. Counts and requested bytes stayed the same for every input.

The 256-ID list still requests 29,176 bytes across nine allocations
including growth. The peer requests 29,120 in eight. Next, measure
whether fixed-width payloads can use their known element count to
save reallocations without retaining excess capacity across many runs.

## Repeat the measurements

Print all 17 comparisons from the repository root with Python 3.12.
Each triple shows the previous reader, the new reader and prost-reflect,
in that order. The [paired data](paired.json.gz) include CPU, elapsed
time, p50 and p99. The [before](before/data.json.gz) and
[after](after/data.json.gz) captures also include instruction profiles,
allocator counts and requested bytes.

```sh
python3 -B docs/evidence/reflection-packed-insert/compare.py
```

To rebuild the locked external consumer, choose an available CPU and use
the [same tools as the baseline](../reflection-packed-read/README.md#reproduce-the-comparison).
The runner needs both source commits in the local Git history.

```bash
out="$(mktemp -d)/paired"
taskset -c 4 bash docs/evidence/reflection-packed-insert/rerun.sh "$out"
```

The [runner](rerun.sh) starts at
[`099c102`](https://github.com/mingley/pure-protobuf/commit/099c102512e76ac24cf869542aa8f8f7c262f5e6).
Its runtime matches the parent of
[`d0e8000`](https://github.com/mingley/pure-protobuf/commit/d0e800041cc4143de609e890b8817e4795a705b7).
Only `src/dynamic.rs` and `src/table.rs` change between builds.
The paired comparison runs all six orders of the three readers, then
repeats with the fixtures reversed. All readers reuse warm descriptors,
take identical borrowed bytes and drop fresh owned results inside the
loop. We use the same prost-reflect 0.16.5 / Prost 0.14.4 reader in
every triple. Batch CPU and elapsed time exclude the separately sampled
4,096 individual calls per case. We measure instructions and allocations
separately from the clocks. The visible cgroup reported no throttling
during the 12 blocks on CPU 4 of an AMD EPYC 9V74.

## Compatibility and rollback

The [public consumer](../reflection-packed-read/probe.rs) checks the
values, full input consumption and normalized bytes for 17 fixtures.
Both readers and protoc 35.1 rejected three incomplete inputs.
The [merge tests](../../../tests/dynamic.rs) also cover split and empty
runs, malformed tails and unknown enum numbers between known values.
The same 65 tests passed on the old and new runtimes.

```sh
cargo test --locked -p pbrs --test dynamic
cargo test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
./scripts/conformance.sh
```

[Google v35.1 conformance](conformance.json) passed two required runs
and a recommended run on the clean runtime commit, with 5,631 binary/JSON
and 909 text successes per run through Edition 2023. The runner has
no Edition 2024 cases. The local suite also passed 468 focused checks,
231 reflection-only tests on each of Rust 1.85 and 1.100, Clippy with
all targets and features, and offline cargo-deny.

Revert if field presence, value order or unknown handling changes.
Recheck the [dev-loop rule](../../plan/world-class/README.md#scoreboard)
on the same consumer if a targeted instruction saving falls below 2%
or any primary instruction or allocation count rises over 1%.
