# Loading descriptor sets with source locations

**PK-18b · December 12, 2026 · dev-loop measurements for A12 and A13.**

When you need comments or source spans, [include source information](../../guides/codegen.md#find-the-source-of-a-field)
in the descriptor set. Keep a pool across messages. The work below measures
what happens when the caller needs a fresh pool.

[`134154b`](https://github.com/mingley/pure-protobuf/commit/134154baa56b8bad2a1195a98e545ceead26200c)
used **34–38% fewer instructions** than
[`2f7802a`](https://github.com/mingley/pure-protobuf/commit/2f7802aa23351c6e5c154afb351c597d9759f96d)
to load the three source-rich inputs. The three inputs without source
information took **16–20% fewer instructions**. The peer here is
`prost-reflect` 0.16.5 with Prost 0.14.4.

## Fresh pools from the same borrowed bytes

Each operation loads and drops one pool. The [consumer](../descriptor-cache-20261212/load.rs)
occupies the native cache slot with a different valid file and checks that
successive loads produce distinct descriptors. The peer uses
`DescriptorPool::decode`. Both libraries run their usual validation,
build their own representations and have already processed the input once.
These measurements include the native collision check.

The CPU columns are median microseconds per operation across 12 batches.
The ratios are medians of paired before / after times, so they can differ
from the quotient of the displayed medians. The `+ source` rows add
`--include_source_info` to the same protoc 35.1 invocation.

| Input | Bytes | Before | After | Peer | CPU / elapsed ratio | Instruction change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Person | 437 | 19.15 | 15.82 | 16.03 | 1.207× / 1.208× | −19.55% |
| Person + source | 984 | 41.67 | 27.87 | 28.17 | 1.498× / 1.500× | −34.01% |
| Google api.proto and imports | 3,369 | 83.60 | 70.14 | 95.95 | 1.196× / 1.196× | −16.11% |
| API + source | 28,523 | 402.13 | 243.25 | 233.31 | 1.645× / 1.645× | −38.16% |
| Google descriptor.proto | 13,578 | 371.91 | 297.41 | 346.98 | 1.255× / 1.255× | −19.96% |
| Descriptor + source | 76,742 | 1,578.18 | 1,002.36 | 914.78 | 1.572× / 1.572× | −38.24% |

Relative to the previous pbrs, paired CPU time improved by a factor
of 1.20–1.65. Neither implementation leads on every input. Both Person
cases are within 1.4% of the peer, too close for a reliable ranking on
this host. With source information the Google API and descriptor sets
still cost more CPU time and have higher median p50 and p99 than the
peer. **None of the six reached 3× the peer.**

### Allocations and cache retention

The [counting allocator](../reflection-person-20261207/pool-reuse/meter.rs)
ran in a separate process. Requests include reallocations. Each fresh load
returned all requested bytes. The final column measures a separate case,
bytes still held after the first successful load and drop in a new process,
including the cached input. It was identical before and after.

| Input | Requests before / after / peer | Bytes requested before / after / peer | pbrs retained bytes |
| --- | ---: | ---: | ---: |
| Person | 313 / 247 / 313 | 77,941 / 65,126 / 32,543 | 38,976 |
| Person + source | 785 / 545 / 589 | 123,389 / 96,294 / 61,791 | 45,799 |
| Google api.proto and imports | 1,306 / 1,060 / 1,513 | 224,648 / 188,979 / 149,976 | 106,684 |
| API + source | 6,815 / 4,051 / 4,343 | 889,561 / 585,065 / 449,020 | 282,792 |
| Google descriptor.proto | 5,241 / 3,980 / 4,793 | 929,609 / 756,774 / 533,587 | 476,353 |
| Descriptor + source | 25,587 / 15,340 / 16,290 | 3,400,042 / 2,262,361 / 1,720,425 | 1,048,709 |

pbrs made fewer requests than the peer on all six inputs but requested
more total bytes on every input. An [earlier version](untrimmed.patch) moved the vectors and borrowed path
keys. It also kept spare capacity in the long-lived cache. Its
[retained totals](untrimmed.json) rose to 49,071, 295,736 and 1,122,657
bytes for Person, API and Descriptor with source information. The final version trims the location, path, span and
detached comment vectors and borrows the comment data during indexing.
Retained totals use allocator layouts. Actual resident memory can differ.

### Time for individual loads

[Four fresh processes per library](latency.rs) alternate order, each with
16 warm-ups then 1,024 individually timed loads and drops. The table shows
medians of per-process p50 and p99 in microseconds. Brackets give the range
of p99 across processes. The shared host makes these tails noisy.

| Input | pbrs p50 | Peer p50 | pbrs p99 [range] | Peer p99 [range] |
| --- | ---: | ---: | ---: | ---: |
| Person | 15.0 | 15.2 | 29.5 [29–50] | 35.6 [29–41] |
| Person + source | 25.7 | 25.7 | 55.4 [42–62] | 58.1 [42–90] |
| Google api.proto and imports | 65.7 | 91.8 | 125.8 [109–150] | 145.2 [121–184] |
| API + source | 231.6 | 224.9 | 365.3 [360–383] | 308.9 [256–356] |
| Google descriptor.proto | 293.2 | 334.7 | 460.1 [417–559] | 542.9 [386–695] |
| Descriptor + source | 982.7 | 881.2 | 1,911.2 [1,687–2,031] | 1,203.4 [987–1,840] |

## Why file indexing changed

[The original profile](base.svg) showed that cloning the full source
location vector twice cost 12.28M of 100.60M caller instructions. It also
showed 5.46M instructions in `collect_raw::walk`, which copied entire
nested definitions with their attached comments. The hypothesis was that
the temporary indexes could borrow both sets of data until the public
descriptors were built.

1. [`5daa899`](https://github.com/mingley/pure-protobuf/commit/5daa899d4fa5737b7e343217d1f9fc0042b7de9c)
   indexes slices of paths, spans and comments. Each part keeps the first
   available value. A file retains every raw location in order. In [120
   short repeats](first-index.json) the Person first load without source
   information still took about 2.7% more CPU time than `2f7802a`.
2. [`134154b`](https://github.com/mingley/pure-protobuf/commit/134154baa56b8bad2a1195a98e545ceead26200c)
   also borrows raw messages, enums and extensions during resolution. The
   public descriptors own their data before the temporary index goes away.
   [The new profile](trial.svg) no longer shows either location vector
   clone. It includes the same warm-up and four fresh loads of Google's
   `descriptor.proto` with source information.

[The regression test](../../../tests/dynamic.rs) checks duplicate paths,
detached comments, aliases and a name supplying comments for a field whose
own span must survive. [The peer check](verify.rs) compares every path,
span and comment on two passes across all six inputs. The source-rich
cases contain 41, 381 and 1,591 locations, including 294 leading or
trailing comments and 12 detached blocks.

In [120 pairs](controls.json), the final Person first load without
source information improved to 1.094× before / after CPU and the API
case to 1.144×. Cache-hit timing varied in both directions. Person
without source information gave 1.025×. With source information its
ratio was 0.983× (about 1.7% slower, identical-binary control 0.999×).
This short lookup remains a timing loss to recheck on a quiet host.

The six cache-hit controls still allocate nothing. Instruction counts
changed by less than 0.02% on those hits. Revert on a descriptor mismatch,
an increase in bytes retained by the first load or a repeatable regression
above 1% in primary instruction or allocation counts under the
[dev-loop rule](../../plan/world-class/README.md).

## Replay

Run from the repository root with Python 3.11+. The first command prints the
archived [before](base.json), [after](trial.json), [timings](samples.json),
[short repeats](controls.json) and [tails](tails.json) without building.

```sh
d=docs/evidence/descriptor-source-20261212
bash "$d/replay.sh"
cargo test --locked -p pbrs --no-default-features --features reflect --lib --test dynamic
cargo test --locked -p pbrs --test dynamic --test dynamic_required_merge
./scripts/conformance.sh
```

For new results use the two commits above, Rust 1.100.0, Valgrind 3.24,
protoc 35.1 with matching includes, GNU sed and binutils on Linux. Choose
an available CPU. Set `PROTOBUF_INCLUDE` for a nonstandard header install.
The original shared host was an AMD EPYC 9V74 with glibc 2.41.

```sh
work=$(mktemp -d)
taskset -c 2 bash "$d/replay.sh" "$work/run"
```

[The harness](study.py) reuses the [locked consumer](../reflection-person-20261207/consumer.lock),
[rotating order and clocks](../descriptor-cache-20261212/report.py)
and [instruction counts](../descriptor-cache-20261212/loads.py) from PK-18a.
The runner verifies all input hashes. Callgrind subtracts N operations
from 2N and divides by N. The extra control runs the baseline executable
again. CPU and elapsed samples are in nanoseconds. The tail file stores
schema, mode, sample count, p50 and p99 for each process. To inspect the
discarded version, apply `untrimmed.patch` with `git apply --unidiff-zero`
to an isolated copy of `2f7802a` before the trial build.

**Next for PK-18** is to profile the remaining allocations for packed
paths and spans separately from message and field resolution. Check
mixed packed and unpacked segments and preserve retained size. Broader
OTLP and Envoy workloads, editing and dynamic JSON/text remain open.
These data concern descriptor loading only.
