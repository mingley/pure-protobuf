# Where time goes when you encode one integer

[Reuse an output vector](#reuse-a-buffer-when-you-control-the-output) ·
[Fixed widths](#fixed-widths) · [Changing widths](#changing-widths) ·
[Reproduce](#reproduce)

**Keep the current size calculation.** For a changed ten-byte ID, a
bit-length calculation cut update-and-size time from 3.25 to 1.28 ns
of process CPU. Writing into an existing vector improved from 10.73
to 9.69 ns. Returning an owned vector slowed from 22.27 to 23.03 ns.
Prost took 16.22 ns for the same owned result.

That tradeoff held across widths 8–10. The trial beat current pbrs in
54 of 54 paired blocks for sizing and 51 of 54 for writing into a
reused buffer. It lost **48 of 54** for owned serialization. Shuffled
widths changed the outcome. The sizing change stays in this experiment
only. No fixed-width scalar median reached the 3× target.

## Next experiment

Try a fixed-length slice write for three- and four-byte values in
[the out-of-line encoder](../../../src/wire.rs). Updating a three-byte
ID and encoding into a reused vector took 16.72 ns against 5.54 ns
for Prost. The two-byte control took 8.93 ns and eight bytes took
10.33 ns for pbrs. All three reused-buffer cases allocated nothing.

The [three-byte profile](buffer3.svg) shows an extra libc call inside
`encode_varint_slow` on every write. Disassembly identifies the call
as `memcpy`. The call edge accounts for 17 of the 61 instructions in
that function including callees. The [eight-byte profile](buffer8.svg)
has no such call edge and uses 46 instructions. This is a lead to test.
The traces alone cannot assign the latency difference to the copy.

Keep the single-slice sink contract. Compare every width, owned and
reused buffers, [packed edits](../long-varint-20261212/README.md) and
changing input widths. Check code size and both short paths. Track
generated binding results separately from direct kernel and gRPC work.

## Reuse a buffer when you control the output

For a generated `message Id { int64 id = 1; }`, call `encode` on a
mutable vector. `encode` appends bytes. Clear the vector between
messages and use the bytes before clearing it again. A fresh vector
can grow on the first call or when a larger message arrives.

```rust
use pbrs::Serialize;

let mut id = Id::new();
let mut out = Vec::new();
for value in [1_i64, -1, 128, 0] {
    id.set_id(value);
    out.clear();
    id.encode(&mut out).unwrap();
    assert_eq!(out, id.serialize().unwrap());
}
```

The assertion creates a second output only to check the example.
Use `serialize()` when each result must own its bytes. The [generated
message guide](../../guides/codegen.md#choose-a-type-for-negative-numbers)
explains why a negative `int64` takes ten bytes.

## How to read the measurements

PK-32g · A1, A13 and A15 · December 12, 2026.

All numbers are local dev-loop measurements of [the same generated
`Id`](../../../proto/codec_cases.proto) under the default Rust bindings
and Prost 0.14.4. The message contains a single `int64`. Both peers
encode exactly the same bytes. There is no text or nested validation
work to defer. The [driver](scalars.rs) checks size, output and final
field values. An odd iteration count in each build checks that edits
survive serialization.

| Operation | Timed work | Output ownership |
| --- | --- | --- |
| `set` | Toggle the low bit and update the field | No output |
| `setsize` | Update, then query the length | No output |
| `size` | Query the length again without changing the message | No output |
| `setbuffer` | Clear the vector, update, then encode | Reused |
| `buffer` | Clear and encode the unchanged message | Reused |
| `scalar` | Update, serialize, consume and drop the result | New vector |
| `owned` | Serialize the unchanged message, consume and drop the result | New vector |
| `batch` | Edit the first of 256 IDs of equal width and serialize | New vector |

The setter invalidates the cached size in pbrs. The unchanged cases can
reuse it. Mixing those two states would hide the cost of sizing a changed
message. A reused vector starts with space for exactly the known output.
The [replay](stages.py) checks every scalar operation for zero allocations
or one exact-sized allocation as appropriate. Each process warms up for
64 iterations. The benchmark consumes bytes or lengths with `black_box`.
The individual timings include their own loop and compiler optimizations.
Subtracting independent measurements would not isolate a function.

## The isolated change

[`trial.rs`](trial.rs) replaces the loop in
[`varint_len`](../../../src/wire.rs) only in an archived copy of `4d66e74`.
It retains the one-byte shortcut and calculates the number of extra
seven-bit groups from the significant bits. The checkout keeps the loop.
This tests the hypothesis from [PK-32f](../long-varint-20261212/README.md#remaining-work)
that sizing accounts for the wide scalar slowdown.

[Before profile](base.svg) · [Trial profile](candidate.svg) ·
[Baseline](before.json) · [All 94 cases](samples.json)

With 200,000 ten-byte `scalar` operations plus warmup, Callgrind
attributed 51 instructions per operation to inlined `wire.rs` code
inside the generated serializer, falling to seven in the trial.
Instructions attributed directly to the out-of-line varint encoder stayed at 36. The
consumer’s `text` size fell from 480,680 to 480,204 bytes. This profile
locates instruction savings. It cannot attribute CPU stalls to
a particular instruction.

Each primary row has six peer orders on CPU 4. Two allocation windows
of 1,024 operations must agree. Instruction counts divide the
difference between 2,048 and 1,024 iterations by 1,024. Ir denotes simulated instructions per operation. The [driver](stages.py) checks for at least
2% fewer instructions for `setsize`, `setbuffer` and `scalar` at widths
8–10. It rejects regressions over 1% in instructions, allocation calls or
requested bytes in any row. The trial passed these checks. Controls include
one-entry maps and strings at lengths 1, 127, 128, 16,383 and 16,384,
packed batches, fresh and repeated edits, and unchanged output.

Two alternatives that used more size thresholds added about 21%
instructions to a one-byte `setbuffer` in short exploratory runs.
A variant using `ilog2` also failed that control. The recorded comparison
uses only the smaller `leading_zeros` trial. No alternative changed
production code.

## Fixed widths

[Raw CPU and wall times](orders.json) · [All 61 cases and iteration counts](orders.py)

Each row contains all six peer orders on each of three logical CPUs
(2, 3 and 4). Times are median process CPU ns per operation.
**pbrs** is the original `4d66e74` build. **Trial wins** count blocks
where the trial used less CPU than pbrs. **Ratio** divides Prost CPU
time by original pbrs CPU time within each block and reports the
median. **≥3×** counts individual blocks above that threshold. One
outlying block at width seven does not establish a win.

The input column gives the width in bytes. The fixed input starts at
the largest positive value for that width or `-1` for ten bytes. An
edit flips the low bit without changing the width.

| Case | Input | pbrs | Trial | Prost | Trial wins | Ratio | ≥3× |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setsize | 1 | 1.67 | 1.66 | 1.12 | 12/18 | 0.666 | 0/18 |
| setsize | 2 | 1.67 | 1.45 | 1.11 | 12/18 | 0.679 | 0/18 |
| setsize | 3 | 1.68 | 1.67 | 1.12 | 13/18 | 0.675 | 0/18 |
| setsize | 4 | 1.69 | 1.65 | 1.12 | 16/18 | 0.673 | 0/18 |
| setsize | 5 | 1.89 | 1.23 | 1.12 | 18/18 | 0.591 | 0/18 |
| setsize | 6 | 2.16 | 1.68 | 1.13 | 18/18 | 0.523 | 0/18 |
| setsize | 7 | 2.42 | 1.25 | 1.12 | 18/18 | 0.471 | 0/18 |
| setsize | 8 | 2.70 | 1.32 | 1.12 | 18/18 | 0.422 | 0/18 |
| setsize | 9 | 2.98 | 1.21 | 1.13 | 18/18 | 0.384 | 0/18 |
| setsize | 10 | 3.25 | 1.28 | 1.12 | 18/18 | 0.344 | 0/18 |
| setbuffer | 1 | 8.78 | 8.78 | 4.89 | 10/18 | 0.561 | 0/18 |
| setbuffer | 2 | 8.93 | 8.93 | 5.18 | 12/18 | 0.580 | 0/18 |
| setbuffer | 3 | 16.72 | 16.73 | 5.54 | 8/18 | 0.330 | 0/18 |
| setbuffer | 4 | 17.24 | 17.05 | 5.68 | 10/18 | 0.334 | 0/18 |
| setbuffer | 5 | 17.33 | 17.21 | 6.38 | 13/18 | 0.365 | 0/18 |
| setbuffer | 6 | 17.71 | 17.31 | 6.64 | 14/18 | 0.377 | 0/18 |
| setbuffer | 7 | 16.34 | 16.26 | 7.29 | 11/18 | 0.448 | 0/18 |
| setbuffer | 8 | 10.33 | 9.27 | 7.97 | 17/18 | 0.769 | 0/18 |
| setbuffer | 9 | 10.41 | 9.64 | 8.06 | 17/18 | 0.782 | 0/18 |
| setbuffer | 10 | 10.73 | 9.69 | 8.59 | 17/18 | 0.805 | 0/18 |
| scalar | 1 | 24.41 | 24.95 | 10.33 | 4/18 | 0.426 | 0/18 |
| scalar | 2 | 23.80 | 24.09 | 10.95 | 9/18 | 0.464 | 0/18 |
| scalar | 3 | 22.53 | 23.39 | 11.53 | 3/18 | 0.519 | 0/18 |
| scalar | 4 | 22.66 | 22.91 | 12.01 | 11/18 | 0.534 | 0/18 |
| scalar | 5 | 21.98 | 22.55 | 12.40 | 2/18 | 0.566 | 0/18 |
| scalar | 6 | 22.14 | 22.33 | 11.45 | 9/18 | 0.518 | 0/18 |
| scalar | 7 | 22.12 | 22.02 | 11.73 | 11/18 | 0.532 | 1/18 |
| scalar | 8 | 22.61 | 23.29 | 15.20 | 5/18 | 0.676 | 0/18 |
| scalar | 9 | 22.11 | 23.55 | 15.70 | 0/18 | 0.711 | 0/18 |
| scalar | 10 | 22.27 | 23.03 | 16.22 | 1/18 | 0.739 | 0/18 |
| set | 1 | 1.38 | 1.15 | 1.12 | 13/18 | 0.818 | 0/18 |
| set | 10 | 1.18 | 1.39 | 1.12 | 4/18 | 0.970 | 0/18 |
| size | 1 | 0.56 | 0.56 | 0.61 | 7/18 | 1.078 | 0/18 |
| size | 10 | 0.56 | 0.57 | 0.60 | 7/18 | 1.079 | 0/18 |
| buffer | 1 | 7.91 | 7.86 | 3.93 | 7/18 | 0.500 | 0/18 |
| buffer | 10 | 8.97 | 9.13 | 7.52 | 6/18 | 0.848 | 0/18 |
| owned | 1 | 20.33 | 20.32 | 9.59 | 9/18 | 0.477 | 0/18 |
| owned | 10 | 21.17 | 21.15 | 16.44 | 6/18 | 0.774 | 0/18 |
| batch | 1 | 275.69 | 275.55 | 901.73 | 10/18 | 3.271 | 18/18 |
| batch | 10 | 1002.73 | 1002.84 | 1934.72 | 7/18 | 1.930 | 0/18 |

## Changing widths

[Mixed sequence](mixed.rs) · [Raw paired data](mixed.json) · [Replay](mixed.py)

A second driver cycles through 8,192 deterministic values per shape.
Short means widths 1–3, wide means 8–10 and all means 1–10. It checks
both encoders against each other on every value before timing. Each
pbrs check starts with the cached size invalidated. These timings
include advancing the sequence and belong to a separate executable.
Compare peers inside each row.

The trial improved owned serialization of shuffled wide values in 17
of 18 pairs. Across all widths, the medians differed by only 0.04 ns
and each build won nine pairs. These synthetic distributions cannot
predict the frequency of values in an application.

| Case | Input | pbrs | Trial | Prost | Trial wins | Ratio | ≥3× |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| setsize | short | 2.06 | 2.07 | 1.11 | 7/18 | 0.542 | 0/18 |
| setsize | wide | 4.74 | 1.96 | 1.11 | 18/18 | 0.234 | 0/18 |
| setsize | all | 3.13 | 1.97 | 1.11 | 18/18 | 0.357 | 0/18 |
| setbuffer | short | 12.02 | 11.93 | 9.56 | 10/18 | 0.782 | 0/18 |
| setbuffer | wide | 11.95 | 11.08 | 14.15 | 17/18 | 1.172 | 0/18 |
| setbuffer | all | 13.99 | 13.68 | 11.89 | 13/18 | 0.849 | 0/18 |
| scalar | short | 25.03 | 24.76 | 17.30 | 16/18 | 0.700 | 0/18 |
| scalar | wide | 24.07 | 21.36 | 17.07 | 17/18 | 0.706 | 0/18 |
| scalar | all | 23.12 | 23.08 | 17.60 | 9/18 | 0.763 | 0/18 |

## Reproduce

From the repository root, replay the archived data with Python 3.

```bash
proof=docs/evidence/scalar-encode-20261212
python3 -B "$proof/stages.py" before
python3 -B "$proof/stages.py" samples
python3 -B "$proof/orders.py"
python3 -B "$proof/mixed.py"
```

For fresh measurements, use a Linux checkout containing
[`4d66e74`](https://github.com/mingley/pure-protobuf/commit/4d66e74c9b4f92845a20132dfbe887e82cc1bd8a)
with three allowed CPUs, the locked dependencies and Valgrind. The
[build](build.sh) uses two archives of that revision. Only the candidate
archive receives the [trial sizing function](trial.rs). The checkout
and installed packages stay unchanged. The same code generates the
messages, and the base executable also supplies the Prost reference.
The [consumer](../../../tests/proof/codec_benchmark/Cargo.toml) uses
thin LTO and one codegen unit. This run used an AMD EPYC 9V74 VM,
rustc 1.100.0, protoc 35.1, Valgrind 3.24.0 and Python 3.12.14.
Binary hashes can depend on absolute paths.

```bash
repo=$PWD
proof=$repo/docs/evidence/scalar-encode-20261212
scratch=$(mktemp -d)
(
  set -eu
  cd "$scratch"
  bash "$proof/build.sh" "$repo" base
  python3 -B "$proof/stages.py" before --run
  bash "$proof/build.sh" "$repo" candidate
  python3 -B "$proof/stages.py" samples --run
  python3 -B "$proof/orders.py" --run
  bash "$proof/mixed.sh"
  python3 -B "$proof/mixed.py" --run
  size base.cpu candidate.cpu
  for name in base candidate; do
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="$name.flame" \
      "./$name.cpu" pbrs scalar 10 200000
    callgrind_annotate --auto=no --inclusive=no --threshold=100 "$name.flame" > "$name.txt"
  done
  for width in 3 8; do
    valgrind --quiet --tool=callgrind --compress-strings=no --compress-pos=no \
      --separate-callers=12 --callgrind-out-file="buffer$width.flame" \
      ./base.cpu pbrs setbuffer "$width" 200000
    grep -B1 -A1 '^calls=200064 ' "buffer$width.flame"
  done
  objdump -dC --no-show-raw-insn base.cpu |
    sed -n '/^0.*<pbrs::wire::encode_varint_slow.*>:/,/^$/p'
)
```

The [runtime regressions](../../../tests/runtime.rs) check the size
prediction against base-128 division and remainder on 12,546 inputs.
They also check the high tag of an unknown field, cache invalidation
after edits, omitted defaults and byte payload lengths at both sides
of 127/128 and 16,383/16,384. A correctly sized output slice must
be filled exactly.

```bash
cargo test --locked -p pbrs --test runtime varint
cargo test --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel --test google_shared
cargo +1.85.0 test --locked -p pbrs --lib --test runtime --test repeated_storage
cargo clippy --locked -p pbrs --lib --test runtime --test repeated_storage --test upb_kernel -- -D warnings
cargo check --locked -p pbrs --target thumbv7em-none-eabi --no-default-features --features alloc-only
```
