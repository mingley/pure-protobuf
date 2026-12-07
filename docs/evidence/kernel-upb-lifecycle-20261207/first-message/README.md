# Arena storage in Google's generated Rust bindings

Two changes to pbrs message ownership were compared with
`da798cc79bc2b5cd65d4e115a0c0d789d81bbd16`. The **linked-node** version
reduced heap requests for every generated-message operation in this screen.
Constructing an empty message used 2 requests and 208 requested bytes,
down from 3 and 240. Joining eight independently owned messages used 32
requests and 1,936 bytes, down from 44 and 2,448. Scalar message creation
used about 21% less CPU and the eight-message join used 22–24% less CPU.
Direct C upb still decoded the six-scalar fixture in about half the CPU time.
The linked implementation landed in `c1c367e` with the measured
`src/runtime/arena.rs` (SHA-256 `04af0cd8b39d4528ccea7a63549395636f10246069768fdfc712ac78afb62ce5`).

The first prototype kept the first boxed message pointer in the arena and
spilled later pointers into a vector. It improved flat creation and scalar
decoding, but raised the unpopulated arena from 120 to 128 bytes. Four- and
eight-node parses were slower in both screens. The second prototype stored
each message and one link together, with a head and tail in the arena. That
allowed whole message lists to move between arenas without copying handles.
[First-slot source change](inline.patch) · [Linked-node source change](linked.patch)

## CPU per operation

Each A/B cell shows the median paired percentage change from the same
baseline in two independent eight-block captures. Negative values mean
less process CPU. The fourth column uses a 16-block follow-up, with the
linked candidate bracketed by two invocations of the identical baseline
executable. The final column divides linked CPU by direct C upb CPU within
each block, then takes the median. A value over 1.0 means C used less CPU.

| Operation | First slot A / B | Linked A / B | Linked bracketed | Linked faster blocks | Linked / C |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bare arena create/drop | +3.63% / +4.53% | −22.27% / −24.05% | −22.94% | 15/16 | 0.966× |
| Create/drop `Empty` | −21.45% / −20.92% | −29.59% / −28.90% | −29.31% | 16/16 | 1.621× |
| Create/drop `Scalars` | −18.73% / −15.38% | −20.91% / −20.84% | −20.74% | 16/16 | 2.567× |
| Parse six scalars, 23 bytes | −5.81% / −6.05% | −5.86% / +12.12% | −7.30% | 16/16 | 1.980× |
| Parse two nodes, 6 bytes | +2.45% / −0.35% | −8.66% / −10.51% | −9.24% | 15/16 | 1.833× |
| Parse four nodes, 14 bytes | +1.88% / +3.50% | −1.94% / +2.95% | −1.98% | 11/16 | 1.960× |
| Parse eight nodes, 30 bytes | +2.47% / +1.58% | −4.86% / −1.67% | −5.44% | 14/16 | 2.192× |
| Set owned child, two nodes | −3.65% / −5.25% | −18.60% / −17.53% | −18.48% | 15/16 | 2.382× |
| Set owned children, eight nodes | +1.70% / +0.79% | −23.01% / −22.50% | −24.20% | 16/16 | 2.341× |

The six-scalar and four-node rows changed direction between the first
two linked captures. The follow-up designated those two rows before
timing. It kept the original binaries, rotated equal-length executable
names, alternated run order and used the geometric mean of the bracketing
baseline observations. All 576 observations are retained. The scalar
row had median 185.52 ns baseline, 174.81 ns linked and 89.06 ns C. Its
first/second eight-block changes were −10.08%/−7.07%, with a 1.67%
median absolute difference between identical baseline runs. Four-node
parse had +0.16%/−2.84% halves. Its measured CPU change was within the
2.69% absolute baseline variation. The cause of the
initial +12.12% scalar observation remains unresolved. Separate process
images, address layouts and transient host activity can affect these
short timings. The screen covers request-scoped kernel operations.
Transport, concurrent RPCs and production tail latency require separate
measurements. [Bracketed observations](bracket.csv) · [Analysis](bracket_summary.py)

Five runtime tests covering arena growth, donation, reuse and reclamation
passed with strict provenance under both Stacked Borrows and Tree Borrows
on Miri nightly-2026-12-06. A native test joined two 32,768-message arenas
and dropped both on a thread requesting a 64 KiB stack.
[Lifetime tests](../../../../tests/runtime.rs) · [Ownership invariants](../../../unsafe-invariants.md#pointer-provenance-invariant)

## Heap requests

Each cell is requests / total bytes requested per operation. Reallocation
counts as one request at the new size. The raw tables also include free
calls. Batch sizes of 256 and 512 gave identical per-operation counts.
Instrumentation was built separately from the timed executables.

| Operation | Baseline | First slot | Linked | C upb |
| --- | ---: | ---: | ---: | ---: |
| Bare arena | 1 / 120 | 1 / 128 | 1 / 112 | 1 / 360 |
| Create/drop `Empty` | 3 / 240 | 2 / 216 | 2 / 208 | 1 / 360 |
| Create/drop `Scalars` or parse all six fields | 5 / 342 | 4 / 318 | 4 / 310 | 1 / 360 |
| Parse two nodes | 8 / 396 | 8 / 404 | 7 / 372 | 1 / 360 |
| Parse four nodes | 14 / 640 | 14 / 648 | 13 / 632 | 1 / 360 |
| Parse eight nodes | 27 / 1,192 | 27 / 1,200 | 25 / 1,152 | 1 / 360 |
| Set two owned nodes | 10 / 548 | 9 / 532 | 8 / 484 | 2 / 720 |
| Set eight owned nodes | 44 / 2,448 | 42 / 2,416 | 32 / 1,936 | 8 / 2,880 |

[Baseline counts](base.alloc.csv) · [First-slot counts](inline.alloc.csv) ·
[Linked counts](linked.alloc.csv) · [Rust allocator hook](meter.rs) · [C allocator hook](../stages/meter.c)

## Fixtures, checks and timing

The checked-in `tonic-bench/checked_v4/codec_cases.u.pb.rs` was used
unmodified with the default pbrs kernel. Except for the bare arena
control, Rust called the public generated constructors, parse or owned
`Node::set_child` APIs. The C probe used upb 35.1, its real MiniTables
from the same Rust-generated descriptors, `upb_Message_New`,
`upb_Decode` with required-field checking, and `upb_Arena_Fuse`.
Every decoding iteration created and dropped its own arena. The fusion
row created a separate arena for every node and released the consumed
child after transfer. Recursive values were 1 through the specified
depth. Both backends checked every typed value and final child absence,
exactly reserialized the protoc fixtures, and rejected a truncated scalar
input before and after timing. [Rust operations](probe.rs) · [Recursive C operations](node.c) · [Fixture generator](fixtures.py)

Each ordinary block ran the baseline, direct C and candidate, or their
reverse. The C control used the retained baseline executable in C mode.
The starting order reversed in capture B and case order rotated every
block. A batch took 8,000–250,000 operations depending on the case.
All timing used CPU 4 of an AMD EPYC 9V74 with Rust 1.100.0 Cargo release
defaults, GCC 14.2.0 `-O3 -DNDEBUG`, and protoc 35.1. Each capture recorded
zero additional cgroup throttling events. Other runs and architectures
may produce different timings. The official upb archive SHA-256 was
`428ee54f9a4a8dc6e666143510747b9c8e11d6dca4c9d51c4543d670c526fd7d`.
[First-slot A](inline-samples-a.csv) · [First-slot B](inline-samples-b.csv) ·
[Linked A](linked-samples-a.csv) · [Linked B](linked-samples-b.csv) · [Runner](drive.py)

## Replay locally

From the repository root, recompute every reported median from the
retained observations.

```sh
evidence=docs/evidence/kernel-upb-lifecycle-20261207/first-message
for label in inline linked; do
  for series in a b; do
    python3 "$evidence/summarize.py" "$evidence/$label-samples-$series.csv" \
      "$evidence/base.alloc.csv" "$evidence/$label.alloc.csv"
  done
done
python3 "$evidence/bracket_summary.py" "$evidence/bracket.csv"
```

For a fresh run, use the pinned toolchain and official C archive described
in the [upb reproduction instructions](../README.md#replay-locally). Give
each run a new empty working directory. The runner builds only the Rust
consumer and small C probes against that archive. It checks both prototype
source hashes, generated bindings and all wire fixtures. Pass `verify`
instead of the CPU number to run the same semantic and allocation checks
without timing. Pass `prepare` to materialize the source and wire inputs.

```sh
work=$(mktemp -d)
cpu=$(python3 -c 'import os; print(max(os.sched_getaffinity(0)))')
bash "$evidence/run.sh" "$PWD" "$carchive" "$work" "$cpu"
```

[Captured executable hashes](binaries.sha256) identify the timing and
allocation binaries. The first-slot build is labelled `candidate` in that
file. The direct C control ran from `base-time`.

A separate run of the `verify` command rebuilt all three Rust versions and
reproduced each captured allocation CSV byte for byte.
