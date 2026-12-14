# Decode repeated values with a shared descriptor

If many messages use the same schema, load the pool once and keep the
descriptor you got from that pool. Passing both to `parse_with_pool`
lets the next message reuse the compiled field table. Each result
owns its values, so you can release or refill the input buffer.

This example uses `pbrs` with the `reflect` feature. The
[Samples schema](../reflection-packed-20261213/cases.proto) declares
`repeated int32 ids = 1`. The [runner](rerun.sh) builds this example
and supplies the descriptor set and both messages.

```rust
use pbrs::{DescriptorPool, DynamicMessage, Value};
use std::{fs, sync::Arc};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let schema = fs::read("cases.fds")?;
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(&schema)?);
    let samples = pool.get_message("study.Samples").ok_or("missing Samples")?;

    for (path, count) in [("one.bin", 1), ("ids.bin", 256)] {
        let bytes = fs::read(path)?;
        let message = DynamicMessage::parse_with_pool(
            samples.clone(), Some(pool.clone()), &bytes,
        )?;
        drop(bytes);
        let ids = message.get_repeated(1).unwrap_or_default();
        assert_eq!(ids.len(), count);
        assert!(matches!(ids.first(), Some(Value::Int32(_))));
    }
    Ok(())
}
```

## Does packing help?

**Yes for both readers here.** Reading IDs 0 through 255 in a packed
field took 4.58 µs of CPU time with pbrs and 4.49 µs with prost-reflect.
One tag per ID took 6.10 and 12.64 µs respectively. All four layouts
below decode to the same values and serialize to the same 387 bytes.

| Wire form for field 1 | Input bytes | pbrs CPU | prost-reflect CPU | Paired CPU ratio and range |
| --- | ---: | ---: | ---: | ---: |
| One packed run | 387 | 4.58 µs | 4.49 µs | 0.98× (0.94–1.02) |
| Two packed runs separated by an empty run | 392 | 4.58 µs | 4.61 µs | 1.00× (0.98–1.35) |
| Packed first half, empty run, then individual tags | 517 | 5.36 µs | 8.56 µs | 1.60× (1.55–1.63) |
| One tag per ID | 640 | 6.10 µs | 12.64 µs | 2.07× (1.64–2.25) |

These are local dev-loop results for [`099c102`](https://github.com/mingley/pure-protobuf/commit/099c102512e76ac24cf869542aa8f8f7c262f5e6)
on December 14, 2026. Each time is the median of eight batch averages.
The ratio is the median of eight paired prost-reflect / pbrs CPU times.
Above 1 favors pbrs. The range covers individual pairs.

Across 17 cases, pbrs used less CPU in every pair on **three** (hybrid,
unpacked and expanded). The peer did so on **six** (empty, short, fixed32,
double, bool and scalar). Eight varied. **None reached 3× CPU.** These
results describe dynamic reflection. See the [generated bindings](../readme-20261214/README.md)
for the separate comparison with Prost.

## All cases

Each cell lists pbrs first and prost-reflect second. Times are ns per
message. CPU and elapsed time come from batches. The p50 and p99 columns
are medians of separately sampled per-call percentiles, including clock
overhead. Ir counts instructions per message under Callgrind. Bytes
requested include every growth of a vector, so they can exceed peak
memory. Both `Value` enums occupy 56 bytes on this build.

| Case | CPU | Elapsed | p50 | p99 | Ir | Requests | Bytes requested |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `empty` | 49/17 | 49/17 | 70/40 | 96/51 | 557/124 | 0/0 | 0/0 |
| `one` | 106/104 | 106/104 | 120/120 | 160/141 | 1418/1326 | 2/2 | 728/896 |
| `short` | 429/384 | 429/384 | 436/391 | 466/416 | 5956/5301 | 5/4 | 2296/2240 |
| `ids` | 4576/4493 | 4576/4493 | 4482/4387 | 5704/4918 | 52208/57171 | 9/8 | 29176/29120 |
| `split` | 4580/4608 | 4580/4610 | 4496/4407 | 5343/4842 | 52660/58056 | 9/8 | 29176/29120 |
| `hybrid` | 5359/8561 | 5360/8561 | 5237/8312 | 5919/20230 | 73291/101874 | 9/8 | 29176/29120 |
| `unpacked` | 6102/12643 | 6102/12643 | 6004/12184 | 7156/25343 | 93703/145271 | 9/8 | 29176/29120 |
| `mixed` | 4746/4640 | 4749/4641 | 4657/4506 | 6039/4808 | 60112/62545 | 9/8 | 29176/29120 |
| `wide` | 5254/5002 | 5258/5003 | 5102/4852 | 7848/5874 | 77299/75203 | 9/8 | 29176/29120 |
| `words` | 4524/4130 | 4526/4131 | 4452/4046 | 4918/4402 | 49133/46801 | 9/8 | 29176/29120 |
| `double` | 4518/4108 | 4519/4110 | 4447/3991 | 4697/4708 | 49389/45779 | 9/8 | 29176/29120 |
| `sint` | 4567/4474 | 4567/4474 | 4447/4352 | 4893/4812 | 52843/58997 | 9/8 | 29176/29120 |
| `bool` | 4529/4313 | 4571/4313 | 4442/4196 | 5358/4722 | 50669/52201 | 9/8 | 29176/29120 |
| `expanded` | 6092/13230 | 6092/13231 | 5929/12724 | 8337/26875 | 92295/155521 | 9/8 | 29176/29120 |
| `scalar` | 180/154 | 180/154 | 190/170 | 230/211 | 1917/1968 | 1/2 | 672/680 |
| `several` | 521/518 | 521/518 | 521/531 | 556/586 | 7150/6596 | 8/6 | 1568/1576 |
| `nested` | 411/365 | 411/365 | 446/381 | 500/426 | 5876/4573 | 7/4 | 2032/1792 |

The [original cases](../reflection-packed-20261213/cases.py) include
16 IDs (`short`), mixed varint widths (`mixed`), 256 negative ones
(`wide`), fixed32 (`words`), signed zigzag (`sint`) and a separate
field 6 declared `packed = false` (`expanded`). The [extra layouts](inputs.py)
change only how field 1 arrives. A negative zero in the double fixture
must keep its sign bit.

## Where does the reader spend instructions?

For packed IDs, [pbrs](pbrs.svg) executed fewer instructions than
[prost-reflect](reflect.svg) but had no consistent CPU lead.
The [packed loop](../../../src/table.rs) decodes the field tag once,
then calls [`DynamicMessage::push`](../../../src/dynamic.rs) for each
value. Each call looks up the same key in a tree. In this build,
`push` itself accounted for 15,873 of 52,208 instructions per message
(30.4%), scalar decoding for 23.8% and field dispatch in
`merge_dynamic_entry` for 19.8%. Each share counts only instructions in the named
function. Wall time can vary independently. For fixed32, double and bool, `push` accounted
for 31–33%.

The next experiment is to look up the destination once per packed run.
Keep the current behavior for an empty run, closed enum unknowns, mixed
occurrences and errors after a valid prefix. Check short lists, single
values and nested messages for regressions. Saving a tree lookup may
leave vector growth unchanged. The 256-ID parse requested 29,176 bytes
in nine requests vs. 29,120 in eight for the peer.

## Reproduce the comparison

From the repository root, replay [the saved measurements](data.json.gz)
with Python 3.12. This also prints every CPU ratio and its range.

```sh
python3 -B docs/evidence/reflection-packed-read/report.py
```

For a fresh run, use Linux with cgroup v2, Rust 1.100.0, Python 3.12,
protoc 35.1, Valgrind 3.24 and the pinned Git revision available locally.
Choose an allowed CPU. The [consumer lockfile](../reflection-person-20261207/consumer.lock)
selects prost-reflect 0.16.5 and Prost 0.14.4.

```bash
out="$(mktemp -d)/decode"
taskset -c 4 bash docs/evidence/reflection-packed-read/rerun.sh "$out"
```

- The [driver](capture.py) checks the [consumer](probe.rs) in both builds.
  All 17 valid inputs matched protoc after decoding and re-encoding.
  Both readers agreed on every value, including nested fields. We checked
  the peer cursor and appended a final field to verify both readers reached
  the end. All three implementations rejected a truncated payload, an
  unfinished varint and an incomplete fixed32 followed by another field.
- Each process builds each descriptor pool once. The timed loop starts
  after 64 warmups per case. Both sides borrow the same bytes, clone the
  required handles, decode a fresh owned message and drop it. Schema
  loading, validation against the oracle and re-encoding are outside the
  clock. See [loading costs](../descriptor-source-20261212/README.md)
  and [standalone parsing](../reflection-person-20261207/pool-reuse/README.md)
  for those separate operations.
- Eight pairs alternate reader order and reverse case order. Each batch
  has 1,500–80,000 parses followed by 4,096 individually timed calls.
  The clock run used CPU 4 on an AMD EPYC 9V74. The visible cgroup
  reported no throttling during the paired timings.
- Callgrind measures 256 parses per case. The separate allocator build
  counts 128 parses, including reallocations, and checks that returned
  bytes balance requests. The archive includes tool versions, input
  hashes, executable hashes, per-symbol counts and all paired results.
