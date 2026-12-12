# Why an empty packed field can cost time

**PK-14d · December 12, 2026 · dev-loop only.** A message with no
values can still have storage for less common fields after a clear.
The generated writer then visits those fields. Inlining the empty
check removed a small-write regression in the [copy-saving trial](../packed-direct-20261212/README.md).
But two candidates took more CPU than the shipping writer in **18 of
18 pairs** on an unchanged message containing just two `int64` values.
All patches stay in this experiment.

## Clearing a field in application code

Use `message.packed_fixed32_mut().clear()` to remove the values.
The next write omits the field, including its tag and length. A later
`push(7)` emits only the new value. To reuse the output vector for a
new message, call `out.clear()` too. `message.encode(&mut out)`
appends to any existing bytes. The [public regression test](../../../tests/runtime.rs)
checks explicit empty runs, prior wire bytes, two codecs, an existing
output prefix, and replacing the values with an empty iterator.

```sh
cargo test --locked -p pbrs --test runtime packed_clear_omits_empty_runs_and_reuses_only_new_values
```

## Where the shipping writer stands

On [`ab13d39`](https://github.com/mingley/pure-protobuf/commit/ab13d39e02e9740c51178358215480cbc06bcc66),
**6 of 16** cases reached 3× Prost on CPU and elapsed time in every
pair. Two lost to Prost. The table gives the median paired ratio of
Prost 0.14.4 CPU to pbrs CPU across ten rounds. Higher favors pbrs.
Each row uses the same generated `TestAllTypesProto3` schema.

| Case | Contents at write time | Reused vector | Owned output |
| --- | --- | ---: | ---: |
| `empty` | No fields | 3.86× | 3.54× |
| `cleared` | Empty after clearing `int32` | 2.13× | 1.89× |
| `cold` | `int64` values 0 and 129 | 2.26× | 2.09× |
| `one` | 16 `fixed32` values | 4.09× | 3.72× |
| `wide` | 256 `fixed32` values | 7.05× | 6.05× |
| `mixed` | `cold` plus `one` and two doubles | 2.30× | 2.07× |
| `edit` | `one` with a change before every write | 1.78× | 1.72× |
| `edit-mixed` | `mixed` with the same change | 0.78× | 0.75× |

`cold` refers to the [generated storage](../../../src/generated/test_messages_proto3.rs)
for less common fields. Every timed batch follows a warm-up. The
`cleared` and `empty` messages serialize identically. With reused output
their median CPU times were 65.10 and 35.36 ns. In `edit-mixed` pbrs
allocated a fresh 64-byte packed copy per edit even with reused output.
Prost allocated nothing there.

## Which change helped

The hypothesis was that checking absence before entering the cache
logic would spare calls for unused fields. The [20 small controls](controls.json)
repeat the earlier construction, first-write and repeated-write tests
in one extended driver. Shown below are whole-iteration instructions
for a parsed 16-value repeated write into reused output. The size is
the CPU driver's entire `.text` section, including both libraries.

| Build | Difference from base | Instructions | Controls over +1% | Bytes |
| --- | --- | ---: | ---: | ---: |
| [Base](baseline.svg) | Shipping code | 627 | — | 1,053,821 |
| [Direct](direct.svg) | [Borrow built-in little-endian values](../packed-direct-20261212/direct.patch) | 654 | 10/20 | 1,045,901 |
| [Guard](guard.svg) | [Check absence before dispatch](guard.patch) | 627 | 0/20 | 1,055,085 |
| [Both](both.svg) | Guard then Direct | 627 | 0/20 | 1,050,061 |
| [Split](split.svg) | [Keep wide varint dispatch unchanged](split.patch) | 627 | 0/20 | 1,055,005 |

The extended driver changed the earlier 629 and 656 totals by two
instructions each. Direct still added 27. On `one` with reused output
we saw three separate fixed-width calls for Direct and zero for Both
and Base. On `cleared` Direct had twelve per write and Both had zero.
In the linked `cleared` profiles, two fixed-width functions account
for 41,472 of Direct's 463,727 instructions under `main` (8.9%).
Identical functions can share a symbol. A zero count can mean inlining.

## Why the changes stayed out

The [longer runs](split-long.json) used 18 paired rounds. Here each
number is median CPU nanoseconds per write into reused output. Losses
count rounds with higher CPU than Base.

| Case | Base | Split | Split losses | Both | Both losses |
| --- | ---: | ---: | ---: | ---: | ---: |
| `cold` | 65.34 | 66.83 | 18 | 67.21 | 18 |
| `mixed` | 72.04 | 74.62 | 15 | 73.18 | 15 |
| `edit` | 84.32 | 81.79 | 2 | 64.06 | 0 |
| `edit-mixed` | 213.00 | 189.76 | 2 | 165.71 | 0 |

Both removed one allocation on each edit. Split preserved the
allocation and cut `edit-mixed` instructions by 6.98%. In a
[separate 16-round check](long.json), Guard reduced wide varint calls
from two to zero on `cleared` and reduced instructions by 4.75% with
reused output. Yet Guard lost on owned `cold` in 13 rounds and owned
`mixed` in 14. The [instruction and allocation checks](../../scoreboard.md#win-rules)
alone miss those CPU losses. We stopped before repeating the large
timings. Direct and Both also need a public `PackedCodec` decision and
safety qualification before any runtime use.

## Next experiment

Start with `cold:reuse` and `edit-mixed:reuse`. Compare the same
16-value `fixed32` edit with and without a cleared sibling in cold
storage. Both should write identical bytes. Profile generated sizing
and encoding separately, including the `is_empty` fallback after
`packed_bytes` returns `None`. Check whether the extra cold-field
visits explain the time left after removing the copy. Keep all 20
controls within 1% on instructions and recheck the CPU losses before
running large payloads. Reject any output, custom codec or conformance
regression.

## Replay

Read the saved results without compiling. The last lines of the
`candidates.json` report reproduce the Prost comparison.

```sh
d=docs/evidence/packed-empty-20261212
python3 -B "$d/comparison.py" "$d/controls.json"
for f in baseline guard long split-long candidates; do
    python3 -B "$d/screen.py" "$d/$f.json"
done
```

To rebuild the five consumers on Linux, use a new directory, GNU
patch and size, Valgrind 3.24, and the [PK-14b prerequisites](../packed-fixed-20261212/README.md#reproduce).
The [script](replay.sh) modifies a temporary export only.

```sh
bash docs/evidence/packed-empty-20261212/replay.sh /tmp/packed-empty-replay
```

- The [driver](small.rs) parses and prepares inputs outside the
  timers. It alternates the first `fixed32` between 0 and 1 on edits.
  Each batch writes 64 messages to 64 reused prefilled vectors cleared
  before the timer, or returns fresh owned vectors. Every result must
  match the independent fixture. Verification and drops are outside
  the CPU and elapsed timers. The first batch warms both paths.
- [Screen](screen.py) shuffles cases with seed 1404 and rotates build
  order. The [baseline](baseline.json) used three rounds of 800 batches,
  [Guard](guard.json) used 12 of 2,000 and the [candidate comparison](candidates.json)
  used ten of 2,000. Longer checks used 10,000 batches per round.
  Each paired ratio compares the same round and case.
- Callgrind instruction and call counts subtract eight batches from
  sixteen and divide by 512 writes. The [earlier controls](comparison.py)
  subtract 100 iterations from 200. Both include the loop, clocks,
  resets and verification. Graphs include setup under `main` and the
  warm-up. Separate instrumented binaries count allocations over 512
  writes. Unchanged builds reuse these profiles across timing runs.
- The host was shared x86-64 Linux, AMD EPYC 9V74, glibc 2.41,
  rustc 1.100.0, thin LTO and one codegen unit. Timings include clock
  overhead. No isolated-host tails, confidence intervals, direct upb C,
  generated C++ or transport comparisons were collected.

## Correctness

Every build checked exact bytes, peer decoding and edits through
5 MiB, rejected misaligned and truncated data, and agreed with
`protoc` 35.1 on four values in both directions. Split passed all 52
public runtime tests as a release consumer. On [`0c021a6`](https://github.com/mingley/pure-protobuf/commit/0c021a64cc67457f1a16d56a19d8282e720c0990)
the shipping runtime passed the stable and Rust 1.85 tests, the
`alloc-only` thumb check and [Google v35.1 conformance](conformance.json)
through Edition 2023. Both required runs and the recommended run each
passed 5,631 binary/JSON and 909 text cases. These conformance results
cover the shipping code only.
