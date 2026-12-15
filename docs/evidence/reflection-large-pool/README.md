# How much does a large descriptor pool cost?

A `FileDescriptorSet` with 4,096 one-field messages retained **21.7 MB with
pbrs and 8.3 MB with prost-reflect** before the first parse. Reading two
types added just 1,104 bytes to the pbrs pool. Reading every type added
2.26 MB in total. For applications that use a few types repeatedly, reuse
the [pool and its descriptors](../../guides/codegen.md#read-and-edit-a-message-with-runtime-descriptors).
Loading the schema accounts for most of the memory here.

Dev-loop · Dec 15, 2026 · [pbrs `df6f503`](https://github.com/mingley/pure-protobuf/commit/df6f5030587ece3ff2419f9662f86be8742e7eeb) · [Consumer `a301177`](https://github.com/mingley/pure-protobuf/commit/a301177ca225b6fe33a8aa23408566aa2aa20511) · prost-reflect 0.16.5

## What stays in memory?

These are requested heap bytes still held after setup and after parsing
one packed integer on each active type. Input bytes and the caller's list
of descriptor handles are outside the measurement. The file path includes
the copy that pbrs caches for the process lifetime.

| 4,096 types | After setup | 2 active | 64 active | All active |
| --- | ---: | ---: | ---: | ---: |
| pbrs, loaded from file | 21,698,356 | 21,699,460 | 21,733,684 | 23,959,348 |
| pbrs, individually registered | 20,998,764 | 20,999,868 | 21,034,092 | 23,259,756 |
| prost-reflect, loaded from file | 8,281,217 | 8,281,217 | 8,281,217 | 8,281,217 |

[Dropping each map separately](layout.rs) identified a larger cost than
the parse-table index. Adding the first repeated int32 field to a hand-built
message retained 3,934 bytes in the field-number map and 323 bytes in each
of the two name maps. Those **4,580 bytes per type** account for all
18,759,680 additional bytes between registering 4,096 empty and 4,096
one-field messages. The second field added eight bytes per type. Costs
depend on field count, names and Rust's map layout. [Allocation controls](layout.csv)

## How fast are repeated reads?

Each read parses and drops an owned message. These are median CPU ns per read
for seeded random order in the file-loaded pool. Each cell shows **pbrs /
prost-reflect**. Layout A pins one reader to CPU 4 or four readers to CPUs
1–4. Layout B uses CPU 3 or CPUs 0–3. Each layout ran four blocks.

| Readers | Active types | A | B | A after rebuild | B after rebuild |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 2 | 85 / 115 | 95 / 232 | 92 / 108 | 90 / 123 |
| 1 | 4,096 | 137 / 168 | 265 / 196 | 159 / 226 | 147 / 203 |
| 4 | 2 | 208 / 238 | 224 / 214 | 176 / 260 | 203 / 254 |
| 4 | 4,096 | 270 / 267 | 280 / 266 | 314 / 314 | 289 / 342 |

The winner varied. With four readers and every type active on layout A,
pbrs recorded 266 ns p50 and 451 ns p99, against 261 and 511 ns for
prost-reflect in the first build. Each warm read made two allocator requests
for 728 bytes with pbrs and 896 bytes with prost-reflect. Neither library
demonstrated a consistent 3× advantage.

## Why keep the existing index?

We tested [an ordered map](tree.sh) for the pointer-to-table index in a
private copy of pbrs. Both implementations keep the first two table slots
inline and initialize other tables independently. The trial saved 96,672
bytes on the large file. Individual registration saved only 4,944 bytes
and used 46,374 allocator calls instead of 45,705.

In a pool of 64 types, rotating all 64 in random order used 1,191
instructions per read with the trial and 1,268 today. With 4,096 types
the trial used **1,310 vs. 1,273**, a 2.9% regression in both builds.
Even limiting reads to 64 types in that larger pool took 1,305 vs. 1,267
instructions in the first build. Against the source before PK-18z, the
trial also used 1.5% more instructions on the 4,096-type random read.
The [1% regression limit](../../plan/world-class/README.md#scoreboard)
rules out this replacement.

In the separate [20 mixed reads](../reflection-shared-cache/README.md#warm-reads),
the trial cut instructions by 4.5% for one ID across eight types, but added
0.97% for the first nested type. All 17 original reads and 80 setup cases
kept their allocation counts and requested bytes. The 32 pool controls
changed at least one allocation or retention measure each. The next step
is to measure field-map occupancy on real schemas before proposing any
change to the public descriptor types.

[Callgrind, eight types](current.svg) · [Trial](tree.svg) · [Before PK-18z](earlier.svg) · [Isolated peer](peer.svg) · [Google conformance on the shipping runtime](conformance.json)

## Replay the measurements

From the repository root, use Python 3.10 or newer with assertions enabled.
The saved results need only the standard library.

```sh
ev=docs/evidence/reflection-large-pool
python3 -B "$ev/results.py"
python3 -B "$ev/results.py" --folder "$ev/rebuild"
csv=$(mktemp)
python3 -B "$ev/results.py" --csv > "$csv"
echo "$csv"
python3 -B "$ev/results.py" --controls
python3 -B docs/evidence/reflection-empty-read/repeat.py "$ev"
python3 -B "$ev/test_results.py"
```

The CSV has 2,664 rows. `earlier` is [the pre-PK-18z source](https://github.com/mingley/pure-protobuf/commit/89e9463ff207c9ec74c45390bc21efb2e983d3df),
`current` is `df6f503` and `tree` is the experimental copy. `peer` and
`peer.current` run prost-reflect alone. The mixed controls `in_current` and
`in_tree` also initialize a pbrs pool before timing prost-reflect.

- **Setup** counts the whole pool once, with a single creator. **First**
  measures each new cohort only. Going from two to eight active types
  measures six first reads. Workers split those reads, so small cohorts
  have very few tail samples. **Held** is cumulative for the pool.
- Warm passes read the active set in order, bit-reversed and shuffled with
  a fixed seed. Each reader completes 16,384 operations. CPU covers the
  union of worker intervals on the process clock. A separate 2,048 samples
  per reader supply pooled wall-time p50 and p99. Name lookup, pool creation
  and a wire round trip check are outside the warm times.
- Callgrind and the allocator run separately with one reader. Their values
  repeat across the timing rows. Warm instruction counts cover the first
  256 reads in each order. Each arm and width starts in a new process.
  The main pool trials recorded no cgroup throttling. The mixed trials
  recorded 1,390 and 1,185 µs in the first build, 2,410 and 2,355 µs after
  rebuilding. [Pool records](pools.json.gz) · [Mixed records](mixed.json.gz)

## Rebuild locally

The [driver](build.sh) uses the [locked consumer](../reflection-person-20261207/consumer.lock)
on Linux. We used an AMD EPYC 9V74, CPUs 0–4, a four-CPU quota, Rust 1.100,
protoc 35.1, Python 3.12 and Valgrind 3.24. Both source revisions must exist
in the checkout. The extra control suite reuses the 17-input consumer.

```sh
ev=docs/evidence/reflection-large-pool
work=$(mktemp -d)
bash "$ev/build.sh" "$work/pools"
python3 -B "$ev/results.py" --folder "$work/pools"
taskset -c 4 bash "$ev/controls.sh" "$work/controls"
python3 -B "$ev/results.py" --controls --folder "$work/controls/run"
taskset -c 3 python3 -B docs/evidence/reflection-empty-read/repeat.py --capture "$work/controls/run"
```
