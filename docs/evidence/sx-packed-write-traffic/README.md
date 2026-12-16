# Where edited packed IDs allocate

[PK-14y baseline 5b2f316](https://github.com/mingley/pure-protobuf/tree/5b2f3166c91e3dd7dfc3a84182ac2d49013ee584) · [Prior edit study](../sx-packed-mutation/README.md) · [SX results](../../benchmarks/README.md#sx-workloads)

**Held.** The [trial](edit.patch) saved 942 allocation requests and
14,376 live bytes per edited copy. Cached writes took 5.33–6.82%
more instructions. Combined CPU time remained close to Prost.

## Where the 1,014 requests go

The [generated consumer](traffic.rs) reads every field of SX Large,
clones the message and appends 42 to each of 1,000 packed counts lists.
The standard SX benchmark leaves these lists intact. Slice and shared
inputs gave identical allocation results.

| First write | Requests | Requested bytes | Peak live bytes | Copy after output drop |
| --- | ---: | ---: | ---: | ---: |
| Baseline, empty vector | 1,014 | 270,161 | 479,328 | 352,352 |
| Trial, empty vector | 72 | 255,785 | 464,952 | 337,976 |
| Prost, empty vector | 14 | 253,929 | 353,753 | 226,777 |
| Prost, `encode_to_vec` | 1 | 115,754 | 342,531 | 226,777 |

The destination accounts for 14 requests. Both encoders allocate once
and grow 13 times to a capacity of 126,976 bytes. Reserving the exact
115,754 bytes in advance leaves zero requests for Prost 0.14.6 and
1,000 for the [baseline](traffic-base.jsonl). Those are the packed
field caches, 87 × 8 B, 855 × 16 B and 58 × 32 B, totaling 16,232 B.

The trial stores up to two words (16 bytes here) inside the existing
cache. A full varint run ends with its high bit clear. Shorter runs
mark the unused last byte with a high bit and the payload length.
Only [58 buffers](traffic-trial.jsonl) totaling 1,856 B still need a
vector. The original wire still goes through canonicalization.

Requests cover the first write. [Live bytes](traffic.py) start at
clone, excluding prepared inputs. They track requested sizes after
each operation, excluding allocator overhead and transient reallocation
overlap. Rewriting into the same destination allocated nothing. Both
outputs matched Prost, the source stayed unchanged and live bytes
returned to zero after dropping the copy.

## Where the instructions changed

The [isolated stages](../sx-packed-mutation/stages.patch) exclude setup.
Write includes dropping the output. Drop releases the edited copy.
Callgrind Ir measures simulated instructions per operation.

| Shared input | Baseline Ir | Trial Ir | Prost Ir | Baseline requests | Trial requests | Prost requests |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Clone | 1,056,049 | 1,056,049 | 726,289 | 4,003 | 4,003 | 3,003 |
| Append | 496,296 | 496,296 | 435,109 | 1,000 | 1,000 | 1,000 |
| First edited write | 1,091,298 | 1,047,443 | 1,412,012 | 1,014 | 72 | 1 |
| Drop edited copy | 661,700 | 557,457 | 573,011 | 0 | 0 | 0 |
| Combined | 3,253,633 | 3,137,187 | 3,108,183 | 6,017 | 5,075 | 4,004 |

The trial cut combined instructions 3.68% on slice and 3.58% on shared
input. Of [53 operations](sx-trial.jsonl), 37 matched exactly, six
forwarding unchanged lists added 0.019–0.038% and eight uint64 controls
added 12 instructions each. The [public caller](../sx-packed-copy/values.rs)
passed on both builds for canonical reuse, narrowing, owner release,
independent edits, fixed-width merges and a Send-only element.

The [width driver](../sx-record-edit/edit.rs) appends 99 without cloning
and uses empty output for both encoders. First edited writes fell 8.85%
and 4.34% for slice and shared input. **Cached writes regressed** with
unchanged allocations. Unedited lists rose 5.33% and 5.42%, edited
lists 6.63% and 6.82% respectively. The next trial should keep the
original cost of looking up a published payload.

## Paired timings

The [24 randomized blocks](pairs.jsonl) use every ordering of baseline,
the same executable again, trial and Prost. Each process measures 37
operations. Median absolute CPU differences between repeated baselines were 1.18%
and 2.67% for combined slice and shared runs. For isolated writes they
exceeded both CPU changes. The clearest gain came when dropping the
copy. No independent host or tail latency qualification was performed.

## Reproduce

The [53 operations](sx-trial.jsonl) and [eight stages](stages/sx-trial.jsonl)
record requests and bytes over four operations, then total, packed-clone
and allocator instructions over eight. The [23 width controls](widths/trial.json)
give per-operation counts.

From the repository root, use Python 3.11 or newer to check the raw
results.

```bash
d=docs/evidence/sx-packed-write-traffic
prev=docs/evidence/sx-packed-mutation
python3 -B "$d/check_traffic.py" "$d"
python3 -B docs/evidence/sx-packed-copy/sx_cost.py "$d"
python3 -B "$prev/profile.py" "$d/stages"
python3 -B "$prev/widths.py" "$d/widths"
python3 -B "$prev/test_timing.py"
python3 -B "$prev/timing.py" "$d"
```

Follow the [SX setup](../../../bench/sx/README.md), set `SX_GRPC_DIR`
and cache locked dependencies. This run used Linux x86-64, Rust 1.100.0,
protoc 35.1 and Valgrind 3.24. The [build](sx.sh) uses temporary copies,
fat LTO, optimization level 3, one codegen unit and unoptimized build
scripts. [Baseline](base.sha256) and [trial](trial.sha256) share the
same generated consumer and lockfile. Paths can affect binary hashes.

```bash
set -euo pipefail
d=docs/evidence/sx-packed-write-traffic
out=$(mktemp -d)
taskset -c 3 bash "$d/replay.sh" "$out"
# Inspect the edit instruction and allocation improvements before timing.
taskset -c 3 python3 -B docs/evidence/sx-packed-mutation/timing.py "$out" measure
```
