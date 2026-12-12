# Discarding a packed field and editing its neighbor

**PK-14e · dev-loop · December 12, 2026** on [`b002d16`](https://github.com/mingley/pure-protobuf/commit/b002d16435239c27487912289eb2bcdcafda7729).
The shipping API can discard an unread list without decoding it.
Clearing a sibling can also slow later writes even when they produce
identical bytes. We measured both costs. The runtime trial stays out.

## Which operation should I use?

- **Discard a parsed list without reading it.** Use
  `message.set_packed_int32([])`. The generated setter replaces the
  storage directly. When a field is already known to be absent, leave
  it alone. Even assigning an empty list can create sibling storage.
- **Clear and refill a vector you already use.** Calling
  `message.packed_int32_mut().clear()` retains the vector's capacity.
  Getting the mutable view first decodes any pending wire values.
  Calling `message.packed_int32().is_empty()` can also decode them.

In the [public consumer](discard.rs), every input contained a
`fixed32` field with value 42. After parsing, we dropped the `int32`
values, checked the remaining bytes, appended 9 and verified both
fields. Numbers give allocation requests and cumulative requested
bytes for just the indicated operations. They exclude parsing,
verification, deallocation costs and elapsed time.

| Initial list | Action | Discard requests / bytes | Push one later |
| --- | --- | ---: | ---: |
| Absent | No action | 0 / 0 | 3 / 712 |
| Absent | Mutable clear | 2 / 696 | 1 / 16 |
| Absent | Replace | 1 / 592 | 2 / 120 |
| 16 unread values | Mutable clear | 1 / 64 | 0 / 0 |
| 16 unread values | Replace | 0 / 0 | 2 / 120 |
| 4,096 unread values | Mutable clear | 6 / 32,256 | 0 / 0 |
| 4,096 unread values | Replace | 0 / 0 | 2 / 120 |

[Full counts](discard.csv) include checking first. The [allocation
regression](../../../tests/repeated_storage.rs) protects replacement of
a present unread field in this generated schema. Substituting mutable
clear in a local control produced six requests and failed that test.

## Same output, different cost

[PK-14d](../packed-empty-20261212/README.md) found a loss on mixed
edits. Here `one` contains 16 `fixed32` values. `kept` sets and clears
an `int32` sibling once before timing. This retains the generated
message's separately allocated group of less common fields. Both
messages emit the same 67 bytes. For the edit cases we alternate
the first value between 0 and 1. `edit-mixed` also has two `int64`
values and two doubles.

Median process CPU ns per public write into reused output, including
the edit where indicated. Ratios are medians of paired Prost 0.14.4
time divided by shipping pbrs time, over [12 rounds](paired.json).

| Case | pbrs | Prost | CPU ratio | Elapsed ratio |
| --- | ---: | ---: | ---: | ---: |
| `one` | 35.74 | 128.04 | 3.615× | 3.815× |
| `kept` | 66.12 | 128.43 | 1.939× | 1.979× |
| `edit` | 83.60 | 131.02 | 1.526× | 1.542× |
| `edit-kept` | 205.41 | 130.16 | 0.646× | 0.641× |
| `edit-mixed` | 202.24 | 148.86 | 0.742× | 0.738× |

[Timing the phases separately](phases.rs) put the 64-byte allocation
on the pbrs sizing path in all three edit cases. The subsequent write
allocated nothing. On `edit` versus `edit-kept`, sizing took 50.16
versus 104.19 ns and writing took 34.49 versus 67.18 ns. The split
measurement prepares 64 messages, edits outside the timers, then
times sizing and writing in separate loops. Use these results to locate
work. Their sum cannot predict the public one-message operation.
The lower-level methods (`write_to` and Prost's `encode_raw`) run
only in this diagnostic.

In the [baseline](baseline.json), `edit-kept` added about 879
instructions per iteration over `edit`. [Exclusive counts](functions.json)
in the generated `compute_size` rose from 287 to 650 and `write_to`
from 311 to 634. The two methods account for 686 extra instructions,
even after excluding separately called functions.

## Why the narrower change stayed out

The [trial](wide.patch) checks for missing storage only before the
wide varint helper. On `edit-kept` with reused output, that took
four calls down to zero and reduced instructions 3.24%. All [20
small controls](controls.json) stayed inside the [1% limit](../../scoreboard.md#win-rules).
The CPU driver's `.text` grew by 80 bytes. Compare the `edit-kept`
Callgrind profiles under `main` for [base](base.svg) and [trial](trial.svg).

The [16 longer pairs](long.json) show the tradeoff. On `kept` with
reused output, CPU fell from 66.05 to 61.61 ns, winning every pair.
On owned `edit-kept` it rose from 201.35 to 215.30 ns, losing 14
pairs. Owned `edit-mixed` went from 210.83 to 224.96 ns, losing all
16. Allocations were unchanged. No runtime change shipped.

## Next experiment

Coordinate with GN-02 before changing the [generator](../../../src/codegen/encode.rs).
Prove which generated storage types can return `None` from
`packed_bytes` for a nonempty field. Check whether any of them need
the second size and iteration path. Preserve noncanonical input
handling, custom runtimes and older generated consumers. Compare
generated code size, the two identical-output controls, both ownership
modes and all 20 small cases before returning to larger payloads.

## Reproduce

Read the saved profiles without building anything.

```sh
d=docs/evidence/packed-sibling-20261212
for f in baseline paired long; do
    python3 -B "$d/probe.py" "$d/$f.json"
done
python3 -B "$d/probe.py" --controls "$d/controls.json"
python3 -B "$d/functions.py" "$d/functions.json"
cat "$d/discard.csv"
```

For a fresh Linux run use the [previous prerequisites](../packed-empty-20261212/README.md#replay)
and an unused directory. The script exports the pin, rebuilds the
real consumers, tests the trial, then restores the base for the
discard recipe.

```sh
bash docs/evidence/packed-sibling-20261212/replay.sh /tmp/packed-sibling-replay
cargo test --locked -p pbrs --test runtime editing_fixed32_after_clearing
cargo test --locked -p pbrs --test repeated_storage replacing_an_unread
```

The [probe](probe.py) extends the earlier checked fixtures. Public
writes use batches of 64 with all outputs verified after timing.
The baseline used eight rounds of 1,400 batches. The paired and
longer runs used 12 of 2,000 and 16 of 10,000 respectively. Each
rotated build order. Long runs reused instruction and allocation
profiles. Callgrind counts subtract eight batches from sixteen and
divide by 512, including the loop, timers and verification. Allocation
counts use a separate binary. The shared host was x86-64 Linux,
AMD EPYC 9V74, glibc 2.41, Rust 1.100.0, thin LTO and one codegen unit.

The trial passed 53 release consumer tests from [`e738605`](https://github.com/mingley/pure-protobuf/commit/e7386051612d9f4bc109821125c0dfe3e7a29d8f).
Both builds passed exact-byte, malformed and truncated input checks
and a four-value `protoc` 35.1 round trip. [Google conformance](conformance.json)
covers shipping code through Edition 2023 only. Each of the three
passes had 5,631 binary/JSON and 909 text successes. The separate
[storage test](https://github.com/mingley/pure-protobuf/commit/ed63b1ab2f3ed5dc07c53bc0f1ccd8931dbf2d64)
also passed on Rust 1.85. No controlled-host tails, direct upb C,
generated C++, reflection or gRPC comparisons were run here.
