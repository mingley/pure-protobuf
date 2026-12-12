# Encoding integer fields after an edit

[Edit packed numbers](../../guides/codegen.md#edit-a-repeated-number-in-place) ·
[Reuse an output buffer](../scalar-encode-20261212/README.md#reuse-a-buffer-when-you-control-the-output) ·
[Results](#results-by-width) · [Reproduce](#reproduce)

**Updating and serializing 256 three-byte IDs took 943 ns of CPU,
down from 1,923 ns.** Prost 0.14.4 took 982 ns. For four-byte IDs
the same operation fell from 1,936 to 961 ns, against 1,058 ns for
Prost. Both cases improved over the previous pbrs in all 18 pairs
and beat Prost in 17.

For **one three-byte ID**, updating and encoding into a reused vector
fell from 16.65 to 9.52 ns. Returning a new vector rose from 22.25 to
22.76 ns. Prost took 5.49 and 11.44 ns respectively. If the caller
can consume the output before the next message, `clear()` the vector
between calls to `encode`. For independent owned bytes, use `serialize`.

These are local development measurements of generated Rust bindings.
Only the one- and two-byte fixed-width batches met the 3× target in
every pair. Neither individual integers nor these batches establish
overall parity, performance on Google's C/C++ messages or gRPC speed.

## What changed

PK-32h · A1, A13 and A15 · December 12, 2026.

[PK-32g](../scalar-encode-20261212/README.md#next-experiment)
identified a call to `memcpy` when writing a three-byte integer. The
hypothesis was that a compile-time slice length would let the compiler
emit direct stores for three and four bytes. The old loop also handled
five through seven. All five widths now use the same [bit split](../../../src/wire.rs)
as the [wide encoder](../long-varint-20261212/README.md#what-changed).
A continuation bit goes on each group except the last. Converting to
little-endian bytes keeps output independent of host byte order.

The sink still receives one slice. The one- and two-byte paths stay
inline. An earlier trial expanded five small loops inside the wide
encoder. Extra register saves and restores pushed eight- to ten-byte
batch instructions up 2.9–4.4%. Keeping the new writes in a separate
function avoided that regression. The CPU executable’s text grew by
480 bytes (480,680 to 481,160). The generated `Id::write_to` for a
vector stayed at 358 bytes.

[Before](base.svg) · [After](candidate.svg)

The three-byte profile counts 200,064 calls including warmup. The
encoder fell from 61 to 43 instructions per call including callees.
The old copy accounted for 17. Disassembly shows no call to `memcpy`
inside either new encoder function in this x86-64 build.

## Instructions and allocations

The [base](https://github.com/mingley/pure-protobuf/commit/4c14a2912add1986a71ab42b91b1defc2b6517ae)
and [runtime change](https://github.com/mingley/pure-protobuf/commit/60816a5eb66db850cd66a906bd51d6052c62ca2d)
used the same generated driver. Across 94 cases, all six targeted
operations reduced instructions by at least 2%, none regressed by
more than 1% and allocation counts and requested bytes matched the
base exactly. All 1,820 neighboring packed input checks also matched.
These satisfy the [dev-loop rule](../../plan/world-class/README.md).
Revert on a wire mismatch or a reproducible break of that rule.

**Ir** is the difference in Callgrind instruction totals between 2,048
and 1,024 iterations, divided by 1,024 and rounded here. Two separate
1,024-iteration allocation counts must agree. The final columns show
allocation requests and total bytes requested per operation. The
packed path still allocates temporary storage.

| Operation | Bytes | Before Ir | After Ir | Change | Prost Ir | pbrs calls / B | Prost calls / B |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setbuffer | 3 | 145 | 127 | -12.4% | 93 | 0 / 0 | 0 / 0 |
| setbuffer | 4 | 154 | 132 | -14.3% | 104 | 0 / 0 | 0 / 0 |
| scalar | 3 | 285 | 267 | -6.3% | 188 | 1 / 4 | 1 / 4 |
| scalar | 4 | 294 | 272 | -7.5% | 199 | 1 / 5 | 1 / 5 |
| batch | 3 | 20,840 | 16,231 | -22.1% | 17,643 | 3 / 2,307 | 1 / 771 |
| batch | 4 | 21,888 | 16,255 | -25.7% | 20,459 | 3 / 2,563 | 1 / 1,027 |

## Results by width

`setbuffer` updates a generated `Id.id` and writes to a cleared,
preallocated vector. `scalar` makes the same update and returns a
fresh vector. `batch` edits the first of 256 packed `Ids.ids` values
and returns a fresh vector. The fixed-width inputs toggle one low bit
and keep the encoded width. The input column gives bytes per integer,
excluding tags and lengths. Both implementations use the same
[schema](../../../proto/codec_cases.proto), validate wire equality
outside the timed section and consume results through `black_box`.

Times are median process CPU nanoseconds per operation across six
orders of the three peers on each of three logical CPUs. Each timing
follows 64 warmups. Wall times are in the raw data. The ratios are
medians of paired times, so dividing table medians can differ. **Wins**
counts pairs faster than the base. **≥3×** counts pairs using at most
one third of Prost's CPU time. Higher ratios favor the new pbrs.

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setbuffer | 1 | 8.71 | 8.84 | 4.91 | 0.980× | 7/18 | 0.563× | 0/18 |
| setbuffer | 2 | 8.77 | 8.84 | 5.16 | 0.986× | 7/18 | 0.584× | 0/18 |
| setbuffer | 3 | 16.65 | 9.52 | 5.49 | 1.755× | 18/18 | 0.577× | 0/18 |
| setbuffer | 4 | 17.20 | 9.58 | 5.67 | 1.798× | 18/18 | 0.597× | 0/18 |
| setbuffer | 5 | 17.36 | 9.97 | 6.32 | 1.742× | 18/18 | 0.643× | 0/18 |
| setbuffer | 6 | 17.64 | 10.24 | 6.64 | 1.716× | 18/18 | 0.649× | 0/18 |
| setbuffer | 7 | 16.27 | 10.66 | 7.24 | 1.534× | 18/18 | 0.691× | 0/18 |
| setbuffer | 8 | 10.22 | 10.13 | 7.64 | 1.012× | 12/18 | 0.765× | 0/18 |
| setbuffer | 9 | 10.23 | 10.38 | 8.03 | 1.000× | 9/18 | 0.779× | 0/18 |
| setbuffer | 10 | 10.55 | 10.32 | 8.55 | 1.031× | 14/18 | 0.830× | 0/18 |
| scalar | 1 | 24.31 | 24.33 | 10.32 | 0.985× | 8/18 | 0.427× | 0/18 |
| scalar | 2 | 23.98 | 23.91 | 10.93 | 1.014× | 13/18 | 0.456× | 0/18 |
| scalar | 3 | 22.25 | 22.76 | 11.44 | 0.979× | 4/18 | 0.508× | 0/18 |
| scalar | 4 | 22.80 | 22.94 | 11.98 | 0.999× | 8/18 | 0.532× | 0/18 |
| scalar | 5 | 22.17 | 22.43 | 12.52 | 0.991× | 4/18 | 0.556× | 0/18 |
| scalar | 6 | 22.26 | 21.89 | 11.47 | 1.021× | 14/18 | 0.526× | 0/18 |
| scalar | 7 | 21.89 | 22.08 | 11.77 | 1.006× | 10/18 | 0.531× | 0/18 |
| scalar | 8 | 22.31 | 22.80 | 15.03 | 0.985× | 3/18 | 0.663× | 0/18 |
| scalar | 9 | 22.08 | 22.00 | 15.59 | 0.999× | 9/18 | 0.715× | 0/18 |
| scalar | 10 | 21.92 | 21.81 | 16.19 | 0.990× | 7/18 | 0.743× | 0/18 |
| batch | 1 | 273.8 | 273.8 | 903.6 | 1.002× | 10/18 | 3.312× | 18/18 |
| batch | 2 | 297.2 | 302.8 | 1,044.9 | 0.988× | 5/18 | 3.441× | 18/18 |
| batch | 3 | 1,922.6 | 943.3 | 982.3 | 2.029× | 18/18 | 1.040× | 0/18 |
| batch | 4 | 1,936.1 | 960.6 | 1,057.9 | 2.008× | 18/18 | 1.104× | 0/18 |
| batch | 5 | 2,014.6 | 1,054.2 | 1,207.6 | 1.908× | 18/18 | 1.142× | 0/18 |
| batch | 6 | 2,023.0 | 1,125.3 | 1,352.3 | 1.794× | 18/18 | 1.202× | 0/18 |
| batch | 7 | 2,083.0 | 1,201.2 | 1,493.2 | 1.730× | 18/18 | 1.246× | 0/18 |
| batch | 8 | 990.6 | 915.0 | 1,628.2 | 1.075× | 18/18 | 1.776× | 0/18 |
| batch | 9 | 994.8 | 916.4 | 1,780.6 | 1.083× | 18/18 | 1.931× | 0/18 |
| batch | 10 | 998.7 | 927.8 | 1,914.4 | 1.077× | 17/18 | 2.060× | 0/18 |

## Changing widths

The [second driver](../scalar-encode-20261212/mixed.rs) cycles through
8,192 deterministic inputs with widths 1–3 (`short`), 8–10 (`wide`)
or 1–10 (`all`). The time includes advancing that sequence. `setsize`
updates a field and asks for the encoded length. Each check invalidates
the pbrs size cache before calling the public method.

Across all widths, the reused buffer beat the base in 18 pairs and
owned output in 15. The wide-only buffer median rose by 0.26 ns.
The sizing control slowed in **every** pair for all three sequences.

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setsize | short | 2.09 | 2.48 | 1.12 | 0.844× | 0/18 | 0.451× | 0/18 |
| setsize | wide | 4.72 | 6.85 | 1.11 | 0.681× | 0/18 | 0.163× | 0/18 |
| setsize | all | 3.10 | 4.54 | 1.11 | 0.688× | 0/18 | 0.245× | 0/18 |
| setbuffer | short | 11.82 | 10.06 | 9.66 | 1.181× | 18/18 | 0.955× | 0/18 |
| setbuffer | wide | 11.83 | 12.09 | 14.07 | 0.987× | 8/18 | 1.060× | 0/18 |
| setbuffer | all | 14.14 | 11.18 | 11.93 | 1.270× | 18/18 | 1.059× | 0/18 |
| scalar | short | 25.05 | 24.67 | 17.43 | 1.012× | 12/18 | 0.703× | 0/18 |
| scalar | wide | 23.59 | 23.76 | 17.10 | 1.004× | 11/18 | 0.720× | 0/18 |
| scalar | all | 23.57 | 22.84 | 17.59 | 1.032× | 15/18 | 0.776× | 0/18 |

## Controls and losses

`buffer` and `owned` encode an unchanged scalar after warming its
cache. At widths three and four the new owned implementation lost
17 of 18 pairs each. `name` and `map` vary the string length.
Other inputs count packed IDs. `widths` cycles through all widths,
`emit` edits a mixed list, and `negative` edits negative IDs. `first`
parses, edits and serializes. `warm` serializes unchanged data whose
packed bytes pbrs can reuse. That result measures a distinct operation.

| Case | Input | Before | After | Prost | Before / after | Wins | Prost / after | ≥3× |
| --- |  ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| buffer | 1 | 7.80 | 7.84 | 3.89 | 1.001× | 10/18 | 0.496× | 0/18 |
| buffer | 2 | 7.93 | 7.98 | 4.45 | 0.999× | 8/18 | 0.563× | 0/18 |
| buffer | 3 | 14.58 | 8.73 | 4.99 | 1.694× | 18/18 | 0.571× | 0/18 |
| buffer | 4 | 14.53 | 8.51 | 4.27 | 1.714× | 18/18 | 0.510× | 0/18 |
| buffer | 7 | 15.14 | 9.07 | 5.81 | 1.662× | 18/18 | 0.640× | 0/18 |
| buffer | 8 | 8.70 | 8.52 | 6.38 | 1.026× | 16/18 | 0.749× | 0/18 |
| buffer | 10 | 8.73 | 8.49 | 7.56 | 1.032× | 16/18 | 0.901× | 0/18 |
| owned | 1 | 20.25 | 19.99 | 9.52 | 1.004× | 11/18 | 0.477× | 0/18 |
| owned | 2 | 20.21 | 20.04 | 10.20 | 1.005× | 12/18 | 0.506× | 0/18 |
| owned | 3 | 19.74 | 20.51 | 10.12 | 0.967× | 1/18 | 0.493× | 0/18 |
| owned | 4 | 19.73 | 20.82 | 10.39 | 0.944× | 1/18 | 0.499× | 0/18 |
| owned | 7 | 19.70 | 20.40 | 11.67 | 0.974× | 2/18 | 0.572× | 0/18 |
| owned | 8 | 20.50 | 20.97 | 15.01 | 0.981× | 4/18 | 0.722× | 0/18 |
| owned | 10 | 20.69 | 20.93 | 16.10 | 0.993× | 7/18 | 0.775× | 0/18 |
| name | 1 | 20.31 | 20.09 | 20.60 | 1.006× | 10/18 | 1.008× | 0/18 |
| name | 16384 | 217.96 | 217.34 | 215.70 | 1.002× | 9/18 | 0.987× | 0/18 |
| map | 16384 | 262.98 | 248.81 | 243.48 | 1.019× | 13/18 | 0.976× | 0/18 |
| widths | 256 | 1,233.9 | 890.2 | 1,273.4 | 1.393× | 18/18 | 1.430× | 0/18 |
| emit | 64 | 184.08 | 174.09 | 268.56 | 1.064× | 17/18 | 1.557× | 0/18 |
| negative | 256 | 996.3 | 924.8 | 1,912.5 | 1.075× | 17/18 | 2.066× | 0/18 |
| first | 64 | 534.32 | 532.07 | 536.98 | 1.009× | 12/18 | 1.013× | 0/18 |
| warm | 64 | 21.28 | 21.06 | 269.54 | 1.007× | 12/18 | 12.741× | 18/18 |

## Why check code placement

The sizing-only benchmark calls the unchanged [`varint_len`](../../../src/wire.rs)
without writing bytes. On a ten-byte value its CPU median moved
from 3.14 to 5.33 ns, with 66 instructions in both builds. In the
fixed-width binaries the five-instruction loop moved from `0x2bae0`
to `0x2bcb0`. In the mixed binaries it moved from `0x22040` to
`0x220b0`. In each pair the 19 instruction bytes match exactly.
In both new binaries the loop begins 48 bytes into a 64-byte block
and spans two blocks.

As a [control](layout.rs), we linked one generated `Id` consumer
four times against the **same candidate library**, shifting the text
section by 16 bytes at a time. The size loop is byte-identical in all
four executables. Only the placement at offset 48 crossed a 64-byte
boundary. It was slowest for ten-byte values in 12/12 blocks.
This supports placement sensitivity. It does not isolate a hardware
cause or erase the measured losses.

These are median **wall** nanoseconds per update and size check,
four million updates per process, four rotated orders on three CPUs.
Compare only within this table.

| Loop address | Offset mod 64 | One byte | Three bytes | Ten bytes |
| --- | ---: | ---: | ---: | ---: |
| `0x30e00` | 0 | 1.66 | 1.94 | 4.50 |
| `0x30dd0` | 16 | 1.66 | 1.96 | 4.49 |
| `0x30de0` | 32 | 1.66 | 1.96 | 4.35 |
| `0x30df0` | 48 | 1.66 | 2.39 | 6.42 |

[Raw placement samples](layout.json) · [Build](layout.sh) · [Replay](layout.py)

## Next experiment

Try a loop-free size calculation with these writes and repeat all
four placements. [The earlier sizing trial](../scalar-encode-20261212/README.md)
hurt owned output with the old encoder. Keep owned and reused output
separate and guard short inputs, unknown fields, exact reservations
and code size. Avoid padding production code to tune one executable.

The [pbrs](owned-candidate.svg) and [Prost](owned-prost.svg) profiles
also show why the owned case needs more work. With one changed
three-byte ID both requested four bytes once. Each attributed 38
instructions to `malloc` and 65 to `free`. The full totals differed
by 79 instructions (267 vs 188). Inspect [generated size and write
work](../../../src/gen_support.rs), including empty unknown-field
checks, before changing the allocator. Measure direct packed emission
separately under PK-14.

## Compatibility

The [runtime tests](../../../tests/runtime.rs) compare 12,546 inputs
against base-128 division and remainder. They check a single write,
exact sink size and untouched sentinels. The new packed edit grows the
payload from 16,383 to 16,384 bytes, exercises values through eight
bytes and shrinks it back. A standalone `build.rs` consumer using
`pbrs::codegen::compile_protos` matched `protoc` 35.1 output and
cross-decoded 10,498 packed values each of `int32`, `int64`, `sint64`
and `uint64`.

The [native conformance report](conformance.json) covers 6,540 cases
through Edition 2023 on `60816a5`. Both required passes and the
recommended pass had zero failures and zero skips. The local cached
Google v35.1 runner had SHA-256
`a6a7e83b92d0bd8b32112268ef84e9a7431191acaf28576fc5aa2e7922fa2157`.
[Shared Rust checks](../../../scripts/test-rust-out-shared.sh) passed
248 tests from 19 upstream suites and one local suite with the existing
five file and two scoped exclusions. The embedded ARM check was
compile-only. Edition 2024, other architectures, full release checks
and claim-grade performance remain open.

## Reproduce

Run from a checkout containing both revisions. Reading the archived
data needs only Python 3.10 or newer. Each command checks the case
list, and `samples` compares the instruction and allocation counts
with `before`. The timing reports also check the order of every peer
in all 18 blocks.

```bash
proof=$PWD/docs/evidence/varint-writes-20261212
for part in before samples orders mixed sweep; do
  python3 -B "$proof/writes.py" "$part" || exit 1
done
```

For fresh local results, use a Linux machine with at least three
available CPUs. The [build script](build.sh) exports the two revisions
to separate directories and stitches the [existing cases](../scalar-encode-20261212/scalars.rs)
into the [generated consumer](../../../tests/proof/codec_benchmark/).
Its lockfile fixes Prost and prost-build at 0.14.4. The release build
uses thin LTO and one codegen unit. This capture used an AMD EPYC
9V74 VM, Rust 1.100.0, protoc 35.1, Valgrind 3.24.0 and Python 3.12.
Absolute paths can affect the executable fingerprints.

```bash
repo=$PWD
proof=$repo/docs/evidence/varint-writes-20261212
scratch=$(mktemp -d)
(
  set -eu
  cd "$scratch"
  bash "$proof/build.sh" "$repo" base
  python3 -B "$proof/writes.py" before --run
  bash "$proof/build.sh" "$repo" candidate
  bash "$proof/../scalar-encode-20261212/mixed.sh"
  for part in samples orders mixed sweep; do
    python3 -B "$proof/writes.py" "$part" --run
  done
  size base.cpu candidate.cpu
  for name in base candidate; do
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="$name.flame" \
      "./$name.cpu" pbrs setbuffer 3 200000
    callgrind_annotate --auto=no --inclusive=no --threshold=100 "$name.flame" > "$name.txt"
    nm -CS --size-sort "$name.cpu" | grep -E 'encode_varint_(slow|medium)|gen_codec_cases_proto::Id>::write_to'
    objdump -dC --no-show-raw-insn "$name.cpu" |
      sed -n '/^0.*<pbrs::wire::encode_varint_.*>:/,/^$/p'
  done
)
```

The archived runs include [baseline](before.json), [costs](samples.json),
[fixed and packed timings](orders.json), [changing widths](mixed.json)
and [neighboring allocation counts](sweep.json). Rebuild the tests on
the runtime revision with these commands.

```bash
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel --test google_shared
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo clippy --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel -- -D warnings
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
bash scripts/test-rust-out-shared.sh --offline
```

For conformance from source, [`scripts/conformance.sh`](../../../scripts/conformance.sh)
builds the pinned Google runner. The local run reused that runner
and applied the same two `--maximum_edition 2023` passes and a third
with `--enforce_recommended`. For the owned profiles use the Callgrind
command above with `./candidate.cpu pbrs scalar 3 200000` and
`./base.cpu prost scalar 3 200000`.

For the separate placement check on Linux x86-64 with GNU binutils
and a linker accepting `--section-start`, use an empty scratch
directory and a checkout with the runtime source from `60816a5`.
The replay expects the same shift loop shape. Other compilers and
other machines can produce different instruction sequences.

```bash
python3 -B "$proof/layout.py"
(
  set -eu
  cd "$(mktemp -d)"
  bash "$proof/layout.sh" "$repo"
  python3 -B "$proof/layout.py" --run
)
```
