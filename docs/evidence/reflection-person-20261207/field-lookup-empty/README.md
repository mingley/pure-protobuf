# Dynamic reflection field lookup and empty parsing

Three experiments on `6efb67c67a7bc32fb32e82a23a32b729a49d8b8f`
improved specific public operations and regressed others. All three were held.
The 12-byte Person uses an integer, a string, explicitly present empty email
and an unknown varint. Both peers checked presence, edited the name, compared
exact serialized bytes and reparsed each other's output. Each experiment
compiled its own unchanged Prost 0.14.4 / prost-reflect 0.16.5 controls with
the same descriptor and input. [Original Person workload](../README.md) ·
[Previous parser setup experiment](../parse-cost/README.md)

The table gives median process CPU in ns per operation across 16 observations.
The last two columns give the median paired change in each eight-block capture.
The peer column is the control linked with that experiment's baseline.
The analysis prints both linked peer controls, wall time and every measured case.

| Experiment and public operation | pbrs baseline | Prototype | prost-reflect | Capture A | Capture B |
| --- | ---: | ---: | ---: | ---: | ---: |
| Dense prefix, pooled Person parse and read | 311.76 | 294.67 | 295.12 | −5.8% | −3.7% |
| Dense prefix, pooled Person parse, edit and write | 388.20 | 368.76 | 765.13 | −5.7% | −5.1% |
| Dense prefix, pooled sparse fields 17/512/4096 | 233.12 | 245.36 | 254.88 | +6.8% | +5.3% |
| Dense prefix, pooled required root and child | 219.21 | 232.35 | 194.13 | +4.2% | +4.4% |
| Shared guard, pooled google.protobuf.Empty, empty wire | 48.26 | 21.18 | 17.48 | −56.0% | −57.0% |
| Shared guard, pool-less google.protobuf.Empty, empty wire | 70.98 | 17.54 | 17.24 | −75.3% | −75.6% |
| Shared guard, pooled Person, empty wire | 48.43 | 51.00 | 15.61 | +2.2% | +7.6% |
| Shared guard, pooled google.protobuf.Empty with an unknown | 93.97 | 99.30 | 71.11 | +2.3% | +7.2% |
| Pool-less guard, pool-less google.protobuf.Empty, empty wire | 71.43 | 13.42 | 17.37 | −82.1% | −80.6% |
| Pool-less guard, pool-less google.protobuf.Empty with an unknown | 115.39 | 115.46 | 71.26 | −1.5% | +0.5% |
| Pool-less guard, pool-less dense scalar fields | 402.98 | 423.51 | 249.87 | +3.8% | +6.8% |
| Pool-less guard, pool-less unknowns on a dense type | 250.28 | 263.94 | 200.07 | +4.7% | +5.2% |
| Pool-less guard, pool-less nested sparse fields | 907.55 | 948.61 | 727.81 | +6.9% | +4.4% |

The dense-prefix experiment indexes a leading run of consecutively numbered
fields and binary-searches the remaining sorted entries. Its measured warm
pool operations made the same heap requests as the baseline. The extra length
in the compiled table increased cumulative requested bytes by eight for each
freshly compiled table in the pool-less controls.
[Patch](experiments/dense-prefix/implementation.patch) · [Raw clocks](experiments/dense-prefix/timings.csv.gz)

The shared guard returns a fresh message when the descriptor has zero fields,
the wire is empty and the caller's depth is within the recursion limit.
The narrower guard checks the same empty descriptor and input only in the
public depth-zero `DynamicMessage::parse_with` wrapper. Each guard removed
one 504-byte heap request and one free per pool-less Empty parse. Warm pooled
Empty already made zero requests. The 12-byte pooled Person used three
requests and 824 bytes in pbrs, and three requests and 728 bytes in prost-reflect,
across all three experiments. A separate allocator build counted requests
(including reallocations at their new size), cumulative requested bytes and
explicit frees after warming each case. It ran 256 and 512 operations per
batch. The peer's descriptor retains its pool for each operation.
[Shared patch](experiments/shared-empty/implementation.patch) · [Pool-less patch](experiments/poolless-empty/implementation.patch) · [Heap measurements](allocations.csv.gz)

The four-line pool-less guard increased the separately linked x86-64
`DynamicMessage::parse_with` function from 134 to 231 bytes. The nonempty
branch still called the same merge routine, whose symbol remained 274 bytes
in both shape consumers. The clock results include wrapper and binary-layout
effects. All controls used release binaries, Rust 1.100.0, protoc 35.1 and
CPU 4 of an AMD EPYC 9V74. Each block rotated operation order and the starting
positions of the two pbrs and two peer runs. The first five captures recorded
zero additional cgroup throttling events. The final pool-less capture recorded
two events totaling 39.42 ms for the cgroup. The three pool-less regressions
above also occurred in its first capture. [Builds, source fingerprints and descriptor hashes](environment.json) · [Shared raw clocks](experiments/shared-empty/timings.csv.gz) · [Pool-less raw clocks](experiments/poolless-empty/timings.csv.gz)

The next cost to isolate is fresh table compilation in the `None` arm of
`DynamicParseCtx::table_for`. In the pool-less experiment's baseline, the
same four-field dense parse took 270.93 ns with the pool and 402.98 ns
without it. The heap batches showed one request for 672 bytes versus seven
requests for 1,374 bytes. A same-binary comparison with a caller-retained
table for one specific descriptor would separate compilation and allocation
from per-field dispatch. It should include a foreign descriptor, a descriptor
mutated after its last shared owner drops, and MessageSet and extension checks
before reusing a prepared table. [Root table selection](../../../../src/table.rs) · [Current descriptor ownership tests](../../../../tests/dynamic.rs)

## Replay

From the repository root, the first command analyzes the archived records.
The three runs contain 4,480 clock observations and 688 heap batches. The
heap file also includes pool-less shape controls measured independently of
the first two timing studies. Pass `--clock wall_ns` to inspect elapsed
time in place of process CPU.

```sh
probe=docs/evidence/reflection-person-20261207/field-lookup-empty
for study in dense-prefix shared-empty poolless-empty; do
  python3 "$probe/analyze.py" "$probe/experiments/$study" --allocations
done
```

To rebuild, use Linux, Rust 1.100.0, protoc 35.1 with its include directory,
and the dependencies in the existing locked Person consumer in the Cargo
cache. Each study uses a new scratch directory and can reuse a Cargo target
directory. The prepare step checks fixture and source hashes, both peers'
serialized output, recursion at depths 100/101, pool and descriptor identity,
proto2 required enforcement, oneof replacement, extension 103, unknown
fields, nested messages and packed values at field 4096. The timing step
uses a local CPU selected by the operator. The comparison covers native
dynamic reflection and its peer on this host.

```sh
probe=docs/evidence/reflection-person-20261207/field-lookup-empty
study=poolless-empty
work=$(mktemp -d)
python3 "$probe/prepare.py" --repo "$PWD" --work "$work" --study "$study"
python3 "$probe/capture.py" "$work/$study" --cpu 4
python3 "$probe/analyze.py" "$work/$study/raw" --allocations
```
