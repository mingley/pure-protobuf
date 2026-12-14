# Reusing an output vector for packed int32 messages

**Can the next write reuse the previous output?** Once the consumer has
finished reading, [clear the vector and call `encode`](../../benchmarks.md#reuse-the-output-vector).
If the consumer keeps the bytes, use `serialize()` for a fresh vector.

In these six examples, both libraries wrote into the existing capacity
without allocating. Three of six cleared-buffer cases reached **3× Prost**
on both batch clocks across both links and all four CPUs. Neither full
message did. The fresh-output slowdown remains open.

**PK-04bb · December 14, 2026 · local dev-loop.** These are second writes
using generated Rust bindings from [`e149ba3`](https://github.com/mingley/pure-protobuf/commit/e149ba3d84318c38626c8dc6f9aef7669f4a2a7d)
and Prost 0.14.4. Parsing, the first write, gRPC and C/C++ kernels are
outside the timed operation. All runtime experiments were set aside.

## Check a case

Run from the repository root with Python 3. The first command lists all
18 cases. The second shows timings for each executable and CPU.

```sh
study=docs/evidence/packed-repeat-int32-20261214
python3 -B "$study/reuse.py"
python3 -B "$study/reuse.py" shareshortagain9 shareshortreuse9 sharewidereuse5
cargo test --locked -p pbrs --test repeated_storage packed_int32_
```

Each column divides the named time by **pbrs time with a cleared
vector**. A number above one favors clearing and encoding. Only the
last column compares libraries. Both receive the same input ownership,
and both write to a cleared vector with enough capacity.

| Second write | pbrs fresh | pbrs size then reserve | Prost cleared |
| --- | ---: | ---: | ---: |
| Shared, nine copies of 127 | 1.497–1.562 | 1.166–1.223 | 3.385–3.728 |
| Shared, five copies of 300 | 1.491–1.567 | 1.181–1.223 | 2.419–2.538 |
| Shared, 1 through 8 then 128 | 1.493–1.568 | 1.177–1.220 | 3.452–3.774 |
| Borrowed, 1 through 8 then 128 | 1.496–1.602 | 1.175–1.236 | 3.417–3.788 |
| Full shared message, 1 through 8 then 128 | 1.113–1.183 | 1.023–1.053 | 2.384–2.637 |
| Full borrowed message, 1 through 16 | 1.050–1.150 | 0.944–1.046 | 2.171–2.746 |

For nine copies of 127, pbrs needed 298 instructions and one 11-byte
allocation with a [fresh vector](reuse/old/shareshortagain.svg).
The [cleared vector](reuse/old/shareshortreuse.svg) needed 157 instructions.
[Computing the size first](reuse/old/shareshortreserve.svg) brought that
to 193. These fixed sizes fit after warmup. With a different message
size on every call, a vector may grow or retain more memory than needed.

### Clock and tail checks

These ranges are in nanoseconds for cleared vectors. Each line covers both
links on all four logical CPUs. The timer alone measured 20 ns at p50
and 40 ns at p99. The individual samples include that overhead. Batch
ratios do not establish a 3× tail latency improvement.

| Case | Library | Batch CPU | Batch elapsed | p50 | p99 |
| --- | --- | ---: | ---: | ---: | ---: |
| shareshortreuse9 | pbrs | 11.4–12.5 | 11.1–11.3 | 30 | 50–70 |
| shareshortreuse9 | Prost | 41.5–45.4 | 40.3–44.5 | 60 | 100–110 |
| sharewidereuse5 | pbrs | 11.4–12.3 | 11.0–11.3 | 30 | 50–70 |
| sharewidereuse5 | Prost | 28.6–35.7 | 28.0–33.9 | 40 | 100–110 |
| sharelatereuse9 | pbrs | 11.3–12.4 | 11.0–11.4 | 30 | 50–80 |
| sharelatereuse9 | Prost | 42.7–46.7 | 40.8–45.9 | 60 | 100–120 |
| latereuse9 | pbrs | 11.6–12.6 | 11.2–11.4 | 30 | 51–71 |
| latereuse9 | Prost | 42.7–46.5 | 40.6–45.9 | 60 | 100–120 |
| sharelatefullreuse9 | pbrs | 44.2–49.3 | 42.9–48.8 | 60 | 121–190 |
| sharelatefullreuse9 | Prost | 115.0–119.3 | 113.2–118.1 | 130 | 181–240 |
| fullreuse16 | pbrs | 50.8–63.6 | 49.6–63.1 | 60 | 121–220 |
| fullreuse16 | Prost | 137.2–141.2 | 135.5–140.4 | 150 | 211–221 |

The [caller](reuse.rs.inc) parses distinct messages and writes each one
once before the timed second write. `again` returns and drops a fresh
vector. `reuse` clears and encodes. `reserve` also asks the message for its
length and reserves that space. The caller checks bytes and capacity
outside timing. The [allocation builds](reuse/old/work.json.gz) and
[second link](reuse/new/work.json.gz) count allocation requests and
requested bytes separately from native timing.

The report labels two independent links of the **same runtime** `old`
and `new`. We used [CPU 4](reuse/paired.json.gz) and [CPU 1](reuse/extra/paired.json.gz)
with 2,048 calls per block. [CPU 2](reuse/long.json.gz) and
[CPU 3](reuse/extra/long.json.gz) used 8,192. Each has 16 randomized
paired blocks and 1,024 latency samples per case and link. Ranges
cover median paired ratios on CPU and elapsed clocks. For each pbrs
link the report takes the faster Prost link per block and clock.

## Why the runtime stayed the same

We expected a single check for the cached shared slice to reduce the
cost of [repeated serialization](old/shareshortagain9.svg). The original
caller used 273 instructions for both shared cases and 264 for
[private bytes](old/lateagain9.svg). The public recipe above adds two
operations to the generated caller. Use its own fresh-vector control
when comparing timing and work.

Fresh builds matched all 505 previous work counts, including both
full-message links and the 32-byte boundary. Each trial below stopped
after 38 checks on the generated caller. Neither shared target saved
the required 2% of instructions or allocations in any trial.

| Trial | Shared repeat, either case | Private repeat | Reason to stop |
| --- | ---: | ---: | --- |
| [Return only shared bytes](held/marker.patch) | 275 | 265 | Added work and dropped a retained run for a [custom codec](held/custom.rs) that emits an empty encoding. |
| [Keep a fallback for other runs](held/retained.patch) | 270 | 266 | Preserved the custom result. Shared writes saved 1.10% and private writes regressed 0.76%. |
| [Move initialization onto the cache](held/inner.patch) | 272 | 264 | Preserved the custom result but saved only 0.37% on shared writes. |

The [new storage checks](../../../tests/repeated_storage.rs) exercise
both generated parse paths, reuse the output and verify a shared
subrange across reading, cloning, editing and clearing. The writer
and its [conformance-tested source](../packed-borrow-int32-20261214/conformance.json)
remain unchanged.

```sh
study=docs/evidence/packed-repeat-int32-20261214
python3 -B "$study/compare.py"
python3 -B "$study/trials.py"
```

**Next experiment.** The [previous timing data](../packed-borrow-int32-20261214/README.md#next-experiment)
show four operations slower across all 20 CPU and elapsed ratios.
The two repeat writes had unchanged work. Before another storage
change, compare fresh links with identical source to estimate timing
variation. Profile the full-message writer and the five wider IDs
separately. Keep both output ownership models in the report.

## Reproduce locally

Use Linux, Rust 1.100.0, GNU sed, Python 3 and Valgrind 3.24.0.
The measured host was an AMD EPYC 9V74. Pick four permitted logical
CPUs. Run from the repository root with the base commit available.
The [build](build.sh) creates a temporary source tree. [Profiling](profile.sh)
counts only `packed_window` and divides the difference between
1,000 and 500 iterations by 500.

```bash
study="$PWD/docs/evidence/packed-repeat-int32-20261214"
(
    set -e
    cd "$(mktemp -d)"
    bash "$study/build.sh" old
    bash "$study/profile.sh" old
    bash "$study/reuse.sh"
    bash "$study/stacks.sh"
    cd reuse
    python3 -B "$study/reuse.py" collect --cpus 4 2
    mkdir extra
    (
        cd extra
        ln -s ../old ../new ../field.time ../field.alloc .
        python3 -B "$study/reuse.py" collect --cpus 1 3
    )
    python3 -B "$study/reuse.py" --results .
)
```

To check a rejected trial, follow the
[temporary index procedure](../packed-borrow-int32-20261214/README.md#why-keep-a-copy)
with this study, base `e149ba3` and `name=retained`. After building
the trial run `python3 -B "$study/trials.py" --measure "$name"`
from the temporary `new` directory.
