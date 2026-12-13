# Reuse an output buffer for nested reflected messages

**PK-18h · local dev-loop evidence · December 13, 2026.** When writing a
`DynamicMessage` many times, keep a `Vec<u8>` and call `encode`. The method
appends, so clear the vector between independent messages. Keep the bytes
until the consumer has finished with them.
[Run this example](example.sh) with the replay commands below.

```rust
use pbrs::{DynamicMessage, Serialize, SerializeError};

fn write_one(message: &DynamicMessage, buffer: &mut Vec<u8>) -> Result<(), SerializeError> {
    buffer.clear();
    message.encode(buffer)
}
```

[The change](https://github.com/mingley/pure-protobuf/commit/1f823a77ba7249de0959ca5bda88bf1259b2d285)
uses the length that `encode` already computes when checking the total
size. It remembers one immediate child, the last known singular message
with a length prefix in field order. The writer checks the child's
identity and writes it directly into the destination. A different child,
a repeated field, a group or a map keeps its existing path. A child
can still allocate for its own descendants. No sizes survive the call.

For the [13-byte example](../reflection-child/README.md), the child
previously made two requests totaling 24 bytes on a reused output.
Both disappeared. `serialize()` still makes one pass and returns a fresh
vector. It made four requests totaling 48 bytes on this input.

## What changed on the same host?

The table shows instructions per reused write, requests per write and
the median of paired CPU ratios. CPU columns give baseline time divided
by new time, so higher values favor the change. The builds differ in
release debug information. The baseline is [`fd5bd09`](https://github.com/mingley/pure-protobuf/commit/fd5bd09fac09f4d79fe59e628238fe84a421e665).

| Input | Instructions | Requests | CPU, debug 1 | CPU, debug 0 |
| --- | ---: | ---: | ---: | ---: |
| 13 bytes | −18.61% | 2 → 0 | 1.26× | 1.16× |
| Child with 256 words | −7.87% | 1 → 0 | 1.10× | 1.05× |
| 16,384-byte child | −49.83% | 2 → 0 | 2.28× | 2.25× |
| Chain of 64 children | −3.62% | 124 → 122 | 1.04× | 1.01× |
| Seven words | −4.13% | 0 → 0 | 1.06× | 1.07× |
| Two words and two doubles | −4.02% | 0 → 0 | 1.09× | 1.03× |

- In the [old profile](current.svg) a temporary vector grew during
  `write_scalars`. In the [new profile](nested.svg) total instructions
  fell from 2,112 to 1,719 per write. Descendants keep the buffered
  writer, avoiding the [repeated size walks](../reflection-child/README.md#why-keep-the-buffer)
  that raised instruction count 6.66× at depth 64.
- Inlining descriptor lookup keeps the extra work on flat messages
  small. Versus [inlining alone](access.patch) the 13-byte CPU ratios
  were 1.21× and 1.11×. No allocation count or requested byte total
  rose on the 156 operations. The largest instruction increase was
  0.66% for a fresh scalar write, below the 1% guard.
- CPU losses varied by build. Sizing 256 unpacked integers took about
  11% more CPU with debug 1 and 2% more with debug 0. Sizing a chain of
  four was faster with debug 1 and slower with debug 0. [The report](report.py)
  identifies every CPU ratio below 0.95 and the CSV includes the tails.
- On x86-64 the saved reference and length occupy 16 bytes. For this
  consumer, [frame information](frames.json) shows the maximum stack
  pointer offset for unwinding `encode` rising from 176 to 240 bytes and
  `compute_size` falling from 464 to 128. These offsets describe individual
  functions. Total stack use also depends on callers and nesting. GNU
  `size` reported 11,972 more text bytes in both executables.

## How often did pbrs reach 3×?

Each case had to reach 3× `prost-reflect` 0.16.5 on **CPU, elapsed time,
p50 and p99** in every four-round block across both builds. These are
paired medians on one AMD EPYC 9V74. They cover dynamic messages only.

| Operation | Before | After |
| --- | ---: | ---: |
| Fresh write | 28 / 52 | 32 / 52 |
| Reused write | 37 / 52 | 40 / 52 |
| Length | 20 / 52 | 21 / 52 |

Reused writes gained the 127-, 128- and 129-byte children. The fresh and
length counts also moved on cases where the child shortcut does not
run. Treat those changes as sensitive to code layout and timing.
The [previous study](../reflection-child/README.md) used a single build,
so compare the two columns above within this run.

## What still loses?

The peer used less CPU on fresh writes with 16,383- and 16,384-byte
children in both builds. PK-18i should measure how much goes to copying
the child and growing the output. Keep the one-pass fresh writer, check
length-prefix boundaries and retain the depth and flat controls.
On reuse, the peer took 2.07–2.08× the pbrs CPU time for the 16,384-byte
child and 2.06–2.08× for the 256-word child. Both still miss 3×.

## Check the results

Run from the repository root with Python 3.12. The CSV contains absolute
times, paired ratios and worst block results. Cost columns are populated
only for debug 1.

```sh
study=docs/evidence/reflection-preflight
python3 -B "$study/report.py"
python3 -B "$study/report.py" --csv > /tmp/reflection-preflight.csv
```

The [PK-18g fixtures and method](../reflection-child/README.md#replay-from-the-repository-root)
supply the same 52 inputs, locked Prost 0.14.4 consumer, clocks, allocation
meter, Callgrind batches, tool versions and test commands. The same
baseline executable supplies the peer in each build. Use GNU binutils
on Linux x86-64 for [the frame check](frames.py). Choose one available CPU.

```bash
set -euo pipefail
study="$PWD/docs/evidence/reflection-preflight"
prior="$study/../reflection-child"
before=fd5bd09fac09f4d79fe59e628238fe84a421e665
after=1f823a77ba7249de0959ca5bda88bf1259b2d285
out="$(mktemp -d)/measure"
export CARGO_NET_OFFLINE=true
bash "$prior/prepare.sh" "$out"
cd "$out"
for build in "$prior/build.sh" "$study/release.sh"; do
    bash "$build" current "$before"
    bash "$build" access "$before" "$study/access.patch"
    bash "$build" nested "$after"
done
python3 -B profile.py peer
bash "$prior/flames.sh" current nested
for backend in upb python; do
    PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION="$backend" python3 -B "$prior/check_inputs.py"
done
bash "$prior/check_consumer.sh"
bash "$study/example.sh"
python3 -B "$study/frames.py"
taskset -c 2 python3 -B "$study/timing.py" 1
taskset -c 2 python3 -B "$study/timing.py" 0
python3 -B "$study/report.py" "$out"
```

Compare [before](current.json), [lookup only](access.json),
[after](nested.json) and [peer](peer.json) costs alongside
[debug 1](samples-1.json.gz) and [debug 0](samples-0.json.gz) samples.
The [regression tests](../../../tests/dynamic.rs) cover unequal siblings,
a nested map, repeated children, groups, unknowns, MessageSet, exact split
buffers and a size error before any output. Roll back on a wire mismatch,
a failed size check that modifies the destination or a [conformance](conformance.json)
regression.
