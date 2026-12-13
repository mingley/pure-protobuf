# Does the order of packed IDs change read performance?

**Keep the current decoder.** A trial for long fields was about 3.2×
faster than current pbrs on a field of nine-byte IDs. Against Prost
it reached about 2.2×. With the same mix of six- and nine-byte IDs,
putting the shorter IDs first turned a small win over Prost into a loss.
The [prefix](prefix.patch) and [loop bound](limit.patch) patches are
local experiments. The shipping decoder stays unchanged.

To check this on your schema, keep the number of IDs and their values
fixed and rotate the list halfway. Measure the **first read** in both
orders. Parsing alone can defer work. Keep the original order in your
application because a repeated field preserves order.

Run the archived comparison from the repository root with Bash and
Python 3.12. This needs no build or network access.

```sh
bash docs/evidence/packed-prefix-20261213/replay.sh
```

## Two orders, same values

[The fixture](switch.rs) uses 128 nine-byte IDs and 128 six-byte IDs.
Both orders encode to 1,923 bytes. Each generated consumer parses a
new `Ids` from the same borrowed slice, sums all 256 `int64` values
with wrapping arithmetic, then drops the message. Before timing, the
driver checks the exact sequence, re-encoded bytes and sum.

Each cell below gives **process CPU time ratios** for CPUs 4 and 2,
in that order. Values above 1 favor the denominator. Each result is
the median of 16 paired blocks. We use the faster linked Prost 0.14.4
in each block, separately for CPU and elapsed time.

| ID widths in order | Prost / current | Prost / trial | Current / trial |
| --- | ---: | ---: | ---: |
| Nine then six | 0.699 / 0.696 | 1.070 / 1.054 | 1.520 / 1.521 |
| Six then nine | 0.698 / 0.698 | 0.674 / 0.672 | 0.970 / 0.962 |
| All nine | 0.691 / 0.682 | 2.208 / 2.206 | 3.171 / 3.217 |
| All six | 0.704 / 0.716 | 0.683 / 0.681 | 0.973 / 0.949 |
| Five to nine | 0.775 / 0.773 | 0.740 / 0.734 | 0.954 / 0.939 |
| One to ten | 0.782 / 0.780 | 0.752 / 0.747 | 0.953 / 0.959 |

In either order both pbrs builds requested four allocations totaling
5,112 bytes. Prost requested seven totaling 4,064 bytes. The allocation
probe runs in separate binaries. [All six cases](switch/) include
elapsed time, allocation counts, bytes and simulated instructions.

### Latency per read

The same timing executables also recorded 16 blocks of 1,024 individual
operations after 2,048 warm-ups per process. Each cell is the nearest-rank
**p50 / p99 in ns**, including the empty timer cost of 20 / 31 ns.
Here Prost is the copy linked with current pbrs. The replay shows both.

| Widths | CPU | Current pbrs | Trial pbrs | Prost |
| --- | ---: | ---: | ---: | ---: |
| Nine then six | 4 | 1,713 / 4,096 | 1,131 / 1,783 | 1,182 / 2,193 |
| Nine then six | 2 | 1,713 / 4,076 | 1,131 / 3,335 | 1,182 / 3,345 |
| Six then nine | 4 | 1,712 / 4,126 | 1,763 / 4,187 | 1,182 / 3,355 |
| Six then nine | 2 | 1,703 / 4,076 | 1,763 / 4,126 | 1,182 / 2,003 |
| All nine | 4 | 1,963 / 4,506 | 621 / 922 | 1,322 / 3,505 |
| All nine | 2 | 1,953 / 2,865 | 621 / 721 | 1,322 / 3,475 |

These are **dev-loop** results on a shared AMD EPYC 9V74. The p99
spread and the shifts in unchanged Prost code across builds limit
what we can infer about production latency.

## Where the trial spent time

The [previous experiment](../packed-nine-20261213/README.md) checked
for nine-byte IDs inside the ordinary loop. [This trial](prefix.patch)
checks once at the initial reservation for a long field. It consumes a
leading run in groups of three. Two overlapping 16-byte windows must
show terminators only at offsets 8, 17 and 26. A different width leaves
the whole group to the ordinary decoder. This is why reversing the
same two runs matters.

In the separate 23-case driver, nine-byte reads reached 2.220 / 2.236×
Prost. [Callgrind on current pbrs](controls/base-1000.svg) counted
37,881 simulated instructions per read, including 255 pair calls.
[The trial](controls/trial-1000.svg) took 9,808 instructions with one
prefix call and zero pair calls. Validation stayed at 1,340.
These totals subtract the 500-iteration window from 1,000 and divide
by 500. Keep the different executables separate when comparing results.

The [helper profile](cost.json) also explains why another check inside
the helper would do little for six-byte IDs. The helper itself took
34 instructions per read. The full operation cost **297 extra**, with
263 of those outside the helper. The number of pair calls for widths
one to ten [stayed at 83](separate.json) while the cost rose by 287
instructions. This identifies additional work outside the helper.
It does not establish a particular compiler optimization as the cause.

Both versions reached median 3× on both clocks and CPUs in **6/47**
[control](controls/) and [split-field](segments/) cases. Current pbrs
lost 27 and the trial lost 26 on at least one clock in each capture.
Fifteen of the 47 cases and three of 12 [overlapping grouped inputs](groups/)
exceeded the 1% slowdown limit twice. Prost itself shifted over 2% in
25/47 cases in the first run and 24/47 on repeat.

[Precomputing the last full window](limit.patch) still left
[four of six cases](limit/switch/) over the slowdown limit twice.
We stopped that variant before repeating the full matrix.

**Next experiment.** Isolate the ordinary loop in a function starting
at offset zero on the remaining slice. Check the extra call cost on
short, single-byte and split fields before adding any run detection.
Compare `readsix256` and `readrange256` first, then both orders and
`readnine256`. Only repeat the full matrix if the small screen passes.

## Verify correctness

The [generated regression](../../../tests/runtime.rs) at
[`841845d`](https://github.com/mingley/pure-protobuf/commit/841845df1c71c91b3a6850261ba41c9169b76f35)
switches widths after 126, 127 and 128 nine-byte values, then reverses
the runs. This leaves zero, one or two values after the last triple.
It edits the first value of the second run and checks overflow and
truncation before a following field.

```sh
cargo test --locked -p pbrs --test runtime packed_int64_keeps_each_value_when_a_long_field_changes_width
python3 -B docs/evidence/packed-prefix-20261213/peers.py
```

The second command requires protoc 35.1 and Python `protobuf==7.35.1`
with upb. It builds a temporary [Rust application](peer.rs) from the
checkout. It passes [protoc output](peers.py) to `parse`, `parse_bytes`
and Python upb. All agreed on six reads, six edits and six malformed
inputs. The existing [edition 2023 conformance result](../packed-nine-20261213/conformance.json)
applies to the unchanged runtime. The trials ran in scratch builds.

## Take fresh measurements

Keep [`bb1f81e`](https://github.com/mingley/pure-protobuf/commit/bb1f81e9c683a47d1c015af0a570ff0b92f163e4)
in the clone. Use Linux, Rust 1.100.0, protoc 35.1, GNU patch, taskset
and Valgrind 3.24. [The builder](build.sh) uses thin LTO and one
codegen unit. Set `REPEAT_CPU` to an allowed CPU other than the highest
numbered one. The repeat quadruples the batch iterations. Each
two-block pair alternates build and peer order.

```sh
cargo fetch --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml
work=$(mktemp -d)
REPEAT_CPU=2 bash docs/evidence/packed-prefix-20261213/replay.sh "$work/run"
```

The [scorer](compare.py) keeps the six inputs, 47 comparisons and
12 grouped inputs separate. This covers generated bindings on one
x86-64 host. Other hardware, reflection, direct upb C and C++ kernel
comparisons, and gRPC endpoints remain open.
