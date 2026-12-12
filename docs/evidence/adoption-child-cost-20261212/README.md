# Choosing nested message storage for queries and Any payloads

**Dev-loop evidence from [47412e7](https://github.com/mingley/pure-protobuf/tree/47412e72ffb9184fee0a6bdbf272a94b969e7e1f).**
For a handler that reads every predicate of a recursive query, try
[`owned_message_fields(true)`](../../guides/codegen.md#owned-nested-message-fields).
It used less CPU than default lazy storage in all 12 paired blocks at
both depths. Prost still had the lowest median for each query in both runs.
For 100 records with `Any` payloads, the default decoded faster than owned
in all 12 blocks. Reading all the records reversed that result.

This comparison uses the [public adoption corpus](../../../bench/devloop/adoption/README.md).
The [simple chain](../codec-first-read-20261212/README.md) had one singular
child per level. A query has repeated children, predicates, subqueries and
traversals. The storage switch only changes singular child fields such as
`Predicate.value`, `EdgeTraversal.target` and `Entity.payload`. Both readers
also decode the message inside each `Any` and visit its fields.

## CPU and allocations

Each entry gives the median **process CPU ns** in the [first run](samples.csv)
and [repeat](repeat.csv), then **allocation requests / requested bytes** per
operation. The allocation counts and sizes agreed across both captures.
Decode includes dropping the result. Full read adds the complete field walk
before drop. Every operation decodes a fresh borrowed slice to an owned message.

| Input and operation | pbrs default | pbrs owned | Prost 0.14.4 |
| --- | ---: | ---: | ---: |
| 293 B query, depth 4, decode | 1180 / 1156 · 39/4392 | 877 / 873 · 40/3852 | 810 / 828 · 22/3942 |
| Depth 4, full read | 2268 / 2218 · 47/5140 | 1473 / 1468 · 40/3852 | 1364 / 1358 · 22/3942 |
| 602 B query, depth 8, decode | 2073 / 2034 · 67/8496 | 1691 / 1677 · 69/7400 | 1404 / 1411 · 39/6893 |
| Depth 8, full read | 4152 / 4000 · 79/9656 | 2821 / 2809 · 69/7400 | 2566 / 2504 · 39/6893 |
| 5626 B, 10 entities, decode | 5533 / 5583 · 138/22752 | 5675 / 5593 · 138/20888 | 7044 / 7110 · 186/21288 |
| 10 entities, full read | 19993 / 19481 · 178/29152 | 18764 / 18760 · 178/27288 | 20985 / 20411 · 226/28932 |
| 56398 B, 100 entities, decode | 66649 / 65971 · 1368/227616 | 69027 / 68562 · 1368/208952 | 83962 / 80674 · 1839/209350 |
| 100 entities, full read | 206439 / 208229 · 1768/291616 | 203688 / 201026 · 1768/272952 | 217603 / 212134 · 2239/285578 |
| 88 B sparse control, decode | 226 / 217 · 4/192 | 225 / 217 · 4/192 | 237 / 224 · 2/23 |
| Sparse control, full read | 481 / 468 · 4/192 | 466 / 459 · 4/192 | 491 / 486 · 2/23 |

No case met 3× Prost. At depth eight the full-read CPU ratio of Prost to
owned pbrs was 0.823–0.996× across both runs. For 100 entities it was
1.019–1.104×. All samples remain in the reports, including a 3264 ns
Prost depth-four full read in the first block. The sparse control varies
despite identical allocation counts between pbrs profiles. Treat close
timings as host-specific.

## Where the work goes

For a complete depth-eight query read, the first run gave these estimates.
The last two rows count calls from the named immediate callers only.

| Per operation | Default | Owned | Prost |
| --- | ---: | ---: | ---: |
| Total instructions | 44,716 | 33,617 | 27,288 |
| Self instructions in `Wire::window` | 1,428 | 0 | 0 |
| Self instructions in lazy child initialization wrappers | 684 | 0 | 0 |
| Self instructions in allocator entry points | 8,515 | 7,485 | 4,028 |
| Allocation calls from `Wire::from_slice` | 13 | 3 | 0 |
| Allocation calls from `Repeated` methods | 18 | 18 | 0 |

[Wire windows](../../../src/lazy.rs) serve several field types. The
initialization row covers symbols naming `OnceLock` and `LazyMsg::as_deref`.
These rows exclude callees and work inlined into other functions. A zero
means no incremental instructions under that symbol. Neither row isolates
elapsed time saved by avoiding child creation.

The remaining 69 versus 39 allocation requests make repeated storage
a useful next experiment. [Repeated](../../../src/repeated.rs) boxes the
vector header to keep empty fields small. Measure the cost of that choice
on populated collections and on messages with many empty fields before
changing layout. Keep separate checks for shared forwarding, duplicate
children, defaults and clone behavior. The count of 18 direct calls does
not establish how many allocations a different layout would save.

## Replay and reproduce

From the repository root, use Python 3.10+ to check all 300 rows per
capture. The report prints individual paired CPU ranges, instruction
estimates and allocation counts for all 30 cases, including decode alone.

```sh
proof=$PWD/docs/evidence/adoption-child-cost-20261212
python3 -B "$proof/probe.py"
python3 -B "$proof/probe.py" --replay "$proof/repeat.csv"
```

For a fresh measurement, use Linux, Git with the measured revision available,
GNU sed, Cargo, protoc and Valgrind with Callgrind. The [builder](build.sh)
extracts the pinned consumer, enables its public storage option for the core
schema in the owned build, and reuses the existing allocator and CPU clock.
It exposes the already locked libc dependency to the scratch binary.

```sh
repo=$PWD
proof=$repo/docs/evidence/adoption-child-cost-20261212
scratch=$(mktemp -d)
(cd "$scratch" && bash "$proof/build.sh" "$repo" && python3 -B "$proof/probe.py" --run)
```

- The [driver](driver.rs) calls the existing [CodecCase](../../../bench/devloop/adoption/src/workloads.rs)
  preparation and work methods. The unmodified `codec-inventory` binary
  supplied lengths, wire fingerprints and read checksums. Preparation checks
  decoded equality and independent walks. The loop checks the accumulated
  output. Prost runs in the default executable.
- [Sampling](probe.py) used fresh processes on CPU 4 of a shared AMD EPYC
  9V74, Linux 6.18.64, Rust 1.100.0, thin LTO, one codegen unit, protoc
  35.1, Python 3.12.14 and Valgrind 3.24.0. No cgroup throttle increments
  were recorded. Both captures used the same binaries. Each case ran 32
  warmups, six timing blocks covering all peer orders and two allocation
  blocks in separately instrumented builds. Wall times are retained.
- Two Callgrind processes per case estimate incremental instructions as
  `(Ir(2N) - Ir(N)) / N`. This includes small differences in process setup
  and output formatting, especially for the 100-entity case with N = 4.
  Self costs sum to each trace total. Calls to `malloc`, `calloc` and
  `realloc` reconcile to measured allocation requests after differencing.
  Allocator self instructions also include `free`. Raw traces stay in
  scratch, with totals and named groups saved in the CSV. Symbol names,
  inlining and allocator paths can vary by host. These measurements do
  not cover retained memory, per-call tails or transport performance.
