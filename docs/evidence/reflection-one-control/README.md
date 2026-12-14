# Does faster sizing slow a single packed integer?

**Keep the existing runtime.** [PK-18o](../reflection-fixed-tail/README.md)
rejected a shorter size check for fixed-width fields because writing
one packed `int32` to a reused vector got slower in one release build.
We reproduced that loss in the original consumer, even against a
second invocation of the same baseline executable. The loss did
not repeat consistently in the other consumers.

This is a local dev-loop experiment for PK-18p on December 14, 2026.
Only the temporary consumer includes the proposed change. The source
of the timing difference is still open.

## What the integer costs

Each run writes the three bytes `0a 01 01` for `ids: [1]`. The CPU
times below are medians in ns per operation. Ratios are medians of
paired times, so they can differ from dividing the two time columns.
A base / trial ratio below one favors the unchanged runtime.

| Configuration | Base ns | Trial ns | Base / trial | Repeat / trial | Base / repeat | Trial CPU |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| original.0 | 23.39 | 21.98 | 1.039 | 1.029 | 1.009 | faster |
| original.1 | 22.25 | 23.10 | 0.962 | 0.943 | 1.028 | slower |
| full.0 | 23.20 | 22.13 | 1.057 | 1.043 | 1.019 | faster |
| full.1 | 22.64 | 22.33 | 1.006 | 1.011 | 1.006 | mixed |
| solo.0 | 22.73 | 22.76 | 0.994 | 1.014 | 0.987 | mixed |
| solo.1 | 22.79 | 22.57 | 1.015 | 1.029 | 1.011 | mixed |
| minimal.0 | 22.56 | 21.66 | 1.038 | 1.021 | 1.019 | mixed |
| minimal.1 | 22.18 | 22.02 | 1.015 | 1.024 | 0.984 | faster |

`.0` and `.1` mean release builds with debug info levels 0 and 1.
`original` runs the exact PK-18o program. The `full` and `solo`
configurations run the same modified program with either every fixture
or just the single integer. `minimal` measures only the five operations
of interest. The [method](#workload-and-controls) describes validation.

A direction counts here only if both baseline comparisons point the
same way in all three four-round blocks. This descriptive check does
not establish statistical significance. The two baseline invocations
alone gave median ratios of 0.984–1.028 across configurations.

- **Original consumer.** With debug info, base / trial was 0.938,
  0.962 and 0.983 by block. Repeat / trial was 0.878, 0.979 and
  0.952. The trial used more CPU in 11 of 12 rounds compared to
  the first baseline. All six ratios favored the trial in the default
  release build. For this write both builds kept the same p50 and
  p99 ratios of 1.000.
- **Fixture selection.** The default release build showed a consistent
  win with all fixtures and mixed results with only `one`. With debug
  info both were mixed. Removing other inputs alone doesn't explain
  the original result. Even adding the filter and running the same
  fixtures changed the direction of the median in that build.
- **Separate consumer.** The median ratios favored the trial in both
  builds, but only the build with debug information passed the
  consistency check. The gains are small enough that variation between
  identical baseline invocations matters.

## Does the integer use the changed code?

[`DynamicMessage::encode`](../../../src/dynamic.rs) dispatches to
`encode_one` when the message has one known field. For a packed
`int32` that function computes a variable-length payload and calls
its writer. The trial changes `grouped_fixed_len` for fixed-width
size queries. The integer never visits that helper.

The [base and trial flamegraphs](base.svg) for `original.1` are
byte-identical, so one image covers both. In all eight configurations
the two native runs took 78,347 instructions per 256-write batch
(306.04 per write). Each matching pair had identical inclusive
instruction counts throughout the captured stack. The peer took
480,267 instructions per batch. All five measured operations used
zero allocation requests and requested zero bytes on both sides.
Google's Python and upb backends checked all 52 fixtures.

| Program | Build | Base `encode_one` address | Trial address | Base text bytes | Trial text bytes |
| --- | --- | ---: | ---: | ---: | ---: |
| original | 0 | `0x57ba0` | `0x57c20` | 1,864,913 | 1,865,225 |
| original | 1 | `0x57bc0` | `0x57c30` | 1,864,943 | 1,865,255 |
| full | 0 | `0x57b60` | `0x57be0` | 1,864,585 | 1,864,897 |
| full | 1 | `0x57b90` | `0x57c00` | 1,864,615 | 1,864,927 |
| minimal | 0 | `0x579b0` | `0x57a20` | 1,859,477 | 1,859,789 |
| minimal | 1 | `0x579d0` | `0x57a40` | 1,859,495 | 1,859,807 |

The symbol stayed at 15,306 bytes while the executable's text grew
by 312 bytes. The writer moved in every build, including builds where
the trial won. Those link addresses and instruction counts alone
cannot distinguish layout effects from other timing variation.

## What still misses 3×

Both nine-value size queries used less CPU in the trial against both
baseline runs in all three blocks of each program that measured them.
The 256-value controls had mixed or favorable CPU results. The
peer took 2.667× as long at p50 on nine words or doubles. For the
256-value inputs the peer / base CPU ratios stayed below 3×.

Each cell shows **CPU / elapsed / p50 / p99** in that order. These
are paired ratios for the original consumer. `peer / base` compares
`prost-reflect` with the runtime in the repository. The full CSV
includes every consumer and the second baseline.

| Build | Operation | Base / trial | Peer / base |
| --- | --- | --- | --- |
| original.0 | one/reuse | 1.039 / 1.040 / 1.000 / 1.000 | 6.182 / 6.180 / 5.000 / 4.646 |
| original.0 | words-9/length | 1.053 / 1.053 / 1.000 / 1.000 | 5.646 / 5.644 / 2.667 / 3.258 |
| original.0 | double-9/length | 1.105 / 1.106 / 1.000 / 1.000 | 5.713 / 5.708 / 2.667 / 3.871 |
| original.0 | words/length | 1.066 / 1.066 / 1.000 / 1.134 | 2.108 / 2.107 / 1.729 / 1.937 |
| original.0 | double/length | 1.004 / 1.003 / 1.000 / 1.000 | 2.286 / 2.299 / 1.857 / 2.268 |
| original.1 | one/reuse | 0.962 / 0.962 / 1.000 / 1.000 | 6.413 / 6.411 / 5.000 / 4.415 |
| original.1 | words-9/length | 1.071 / 1.071 / 1.000 / 1.000 | 5.593 / 5.590 / 2.667 / 3.548 |
| original.1 | double-9/length | 1.048 / 1.048 / 1.000 / 1.000 | 5.549 / 5.545 / 2.667 / 3.871 |
| original.1 | words/length | 1.002 / 1.001 / 1.000 / 1.000 | 2.216 / 2.217 / 1.721 / 1.986 |
| original.1 | double/length | 1.063 / 1.063 / 1.000 / 1.132 | 2.129 / 2.126 / 1.857 / 2.006 |

## Check the evidence in a few seconds

Run the [report](report.py) from a checkout with Python 3.12. The CSV
lists one row per build, fixture, operation and process label. Use the
`peer` rows and `*_over_base` columns to see how the current runtime
compares to `prost-reflect`. A ratio greater than one favors the
denominator.

```bash
study=docs/evidence/reflection-one-control
python3 -B "$study/report.py"
python3 -B "$study/report.py" --csv > /tmp/reflection-control.csv
```

## Reproduce the experiment

Use a full Git checkout, Bash, GNU binutils, `patch`, `taskset`,
Python 3.12, Rust 1.100.0, `protoc` 35.1 and Valgrind 3.24.0. Cache the
[consumer's locked dependencies](../reflection-person-20261207/consumer.lock)
first. The measured host was an AMD EPYC 9V74 running Linux x86-64.
We pinned timing to logical core 2. Set `CPU` to an available core. The scripts apply the rejected
patch only to the temporary consumer's private copy of `pbrs`.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-one-control"
work="$(mktemp -d)/probe"
bash "$study/../reflection-child/prepare.sh" "$work"
cd "$work"
export CARGO_BUILD_JOBS=2
bash "$study/build.sh"
taskset -c "${CPU:-2}" python3 -B "$study/sample.py"
bash "$study/profile.sh"
python3 -B "$study/report.py" "$work"
```

To repeat the Google fixture checks, stay in the same shell and
working directory. We used Python protobuf 7.35.1.

```bash
for backend in upb python; do
    PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION=$backend python3 -B "$study/../reflection-child/check_inputs.py"
done
```

[The build](build.sh) uses [4d8bc57](https://github.com/mingley/pure-protobuf/commit/4d8bc571d300c53b23dcc8f1ed650536e000b0d9)
and the `complete` patch from [PK-18o](../reflection-fixed-tail/trials.py).
The runtime at [55ef5fa](https://github.com/mingley/pure-protobuf/commit/55ef5fadbdf1b21f77dda5eb299e56d6f781179f)
has the same `src` tree. Both builds use release optimizations.
Suffix `.0` omits debug information and `.1` adds limited debug
information. The peer uses `prost-reflect` 0.16.5 and Prost 0.14.4.

### Workload and controls

- The [original consumer](../reflection-packed-20261213/probe.rs)
  uses the [52-fixture setup](../reflection-child/prepare.sh). The
  `full` and `solo` runs use the same executable with a fixture filter.
  The former runs all 52 and the latter selects just `one`. Each
  selected fixture still runs fresh serialization, writing to a reused
  vector, then sizing. The [minimal consumer](minimal.rs) starts with
  the reused write and then sizes nine and 256 words and doubles.
- All consumers parse the same wire bytes into both dynamic message
  types. Before sampling, they check both lengths and both encodings.
  The measured write clears an existing vector with capacity for the
  wire bytes, encodes a borrowed message and checks the resulting
  bytes outside timing. Sizing uses `serialized_len` or `encoded_len`.
- [Sampling](sample.py) uses 12 rounds per configuration on one core.
  Each block puts every process label in every position once. `base`
  and `repeat` invoke exactly the same binary and arguments in separate
  processes. Both comparisons share one `trial` run, so the ratios
  are correlated. Only `original` and `solo` start a round. Compare
  processes within each configuration and treat differences across
  programs as descriptive.
- Each [sample](samples.json.gz) records wire size, iterations,
  batch CPU and elapsed time in nanoseconds, then p50 and p99 from
  4,096 individually timed calls. Timer overhead matters at this
  scale. Reported ratios are medians of paired ratios. Absolute times
  are medians of per-run times.
- [Profiles](profiles.json.gz) record size, total Callgrind instructions
  for 256 operations, allocation requests per operation and requested
  bytes per operation. Allocation counts use the [separate meter](../reflection-person-20261207/pool-reuse/meter.rs).
  Stack counts are inclusive. Symbol entries give the link address
  and size in bytes. See [the collector](profile.py).

## Next experiment

Keep the single packed integer as a control. PK-18q will target the
[one-field writer](../reflection-packed-preflight/README.md) directly.
Writing a 256-element fixed-width field still spends more than 3,000
instructions in a reused-vector operation. Test whether the existing
[validated size loop](../reflection-fixed-length/README.md) can
reduce work there. The earlier shared-loop change exceeded its
instruction limit on 30 controls. Leave the rejected tail shortcut out
of that experiment and repeat the integer check in both release builds.
