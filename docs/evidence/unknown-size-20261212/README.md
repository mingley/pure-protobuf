# Edit a protobuf message and keep fields you don’t recognize

If a newer service sends fields your schema doesn’t know, edit the parsed
message. Building a fresh message from the getters loses those fields.
Reusing an output buffer can also save an allocation on each write.

## Forward an ID with a reusable buffer

Suppose your bindings know only `message Id { int64 id = 1; }`.
The sender has added a tracking number at field 2. With the standard
[generated Rust bindings](../../guides/codegen.md), you can change the ID
and pass the tracking number through without knowing its type.

```rust
use pbrs::{Parse, Serialize};

fn rewrite_id(input: &[u8], id: i64, output: &mut Vec<u8>) -> Result<(), Box<dyn std::error::Error>> {
    let mut message = Id::parse(input)?;
    message.set_id(id);
    output.clear();
    message.encode(output)?;
    Ok(())
}
```

`encode` appends bytes. Clear the vector before each independent message
and consume the bytes before reusing it. For a separately owned result,
use `message.serialize()?`. To preserve the **exact input bytes** of an
unchanged message, forward the original buffer. Re-encoding can change field
order or normalize varints.

Try `bash docs/evidence/unknown-size-20261212/check-guide.sh` from the
repository root with Cargo and `protoc` on your path. It compiles this
example, sends two messages through the same vector and decodes the
results with the newer schema. The [six-field example](../unknown-encode-20261212/README.md#keep-new-fields-when-forwarding-an-older-message)
also covers groups, fixed-width numbers and bytes.

## Should we move the unknown-field size loop?

**Keep the current implementation.** In this local dev-loop test, both
alternatives helped when a message carried 32 unknown varints. Both hurt
the much smaller one-field case. The runtime and writer are unchanged.

At `26b6e68358333acaacd10c7cf4ed68d740b02ff0`, PK-32n isolated
`UnknownFields::encoded_len` after the [two-consumer profile](../owned-instructions-20261212/README.md).
The [helper](size.patch) checks for an empty slice before calling a
non-inlined function. The [plain loop](loop.patch) replaces `map` and
`sum` with a `for` loop and lets the compiler decide what to inline.

### How much does the edit cost?

Each cell below shows **median CPU ns per operation**. The trials ran
separately against the same baseline executables. Compare each pair
within its column. A lower value is better.

| Edit and output | Baseline → helper | Baseline → plain loop |
| --- | ---: | ---: |
| Return a fresh vector, three-byte integer | 22.03 → 22.69 | 22.51 → 23.29 |
| Return a fresh vector, mixed widths | 22.39 → 22.91 | 23.09 → 23.57 |
| Reuse capacity, mixed widths | 10.92 → 10.38 | 10.50 → 11.51 |
| Reuse capacity, no unknown fields in forwarding driver | 9.30 → 10.52 | 9.91 → 10.61 |
| Reuse capacity, one unknown varint | 12.46 → 13.49 | 12.43 → 14.02 |
| Reuse capacity, 32 unknown varints | 180.58 → 157.98 | 182.19 → 158.11 |

The standalone [generated consumer](../owned-writer-20261212/choices.rs)
returned a fresh vector for mixed widths in 22.39 ns on the baseline
and 17.09 ns with Prost 0.14.4. With a reusable buffer those values were
10.92 and 12.23 ns. Neither result meets the 3× goal. The [forwarding
driver](../unknown-encode-20261212/unknown.rs) compares only pbrs builds
because it requires preserving the entire unknown suffix. Both changes
lost all 12 paired CPU and wall comparisons with one unknown varint and
won all 12 with 32 in the table above. An additional run at 200,000 edits
per sample shows the same direction in both cases.

### Where did the work go?

For one three-byte ID with no unknown fields, the generated consumer and
the larger codec driver each saved six instructions with the helper. Both
dropped a register save and restore plus four instructions around allocation
and writer setup. The plain loop made both execute 13 more instructions,
including a call to `UnknownFields::encoded_len` on the empty path.

| Instructions per edited ID returned in a new vector | Baseline | Helper | Plain loop | Prost |
| --- | ---: | ---: | ---: | ---: |
| Standalone | 266 | 260 | 279 | 193 |
| Larger driver | 259 | 253 | 272 | 188 |

The pbrs writer took 78 instructions in both consumers throughout. Each
library requested one four-byte allocation. Reused output requested zero.
[Baseline profile](baseline.svg) · [Helper](size.svg) · [Plain loop](plain.svg)

The compiler emitted a call to `map_fold` **per field** in the baseline
forwarding driver. Sizing zero, one and 32 unknown varints took 0, 1 and 32
such calls. The helper took 0, 1 and 1 calls. The plain loop took 1, 1 and 1.
For one unknown varint, the helper increased sizing from 68 to 83 instructions.
For 32 it reduced sizing from 1,091 to 951. Saving instructions on one
path didn’t predict the time to produce a complete message.

## Next experiment

Move only recursive group sizing out of the per-field calculation. Check
whether the compiler can then inline ordinary field sizing without a call
per field or a new call on empty messages. Keep the writer fixed. Measure
one unknown field, 32 fields and nested groups as well as the empty case.
Check that reusing a cleared list, changing integer widths, writing an exact
slice and forwarding to a newer reader still work. Compare both consumers
before deciding whether a runtime change is worthwhile.

## Replay

From the repository root, print all 39 cases per trial and validate the
archived timings, allocation counts and profiles without a Rust build.

```bash
python3 -B docs/evidence/unknown-size-20261212/compare.py
```

In the first table for each trial, the four CPU and wall values are baseline
pbrs, trial pbrs, baseline Prost and relinked Prost. The last two check how
much changing the binary layout can affect unmodified code. Forwarding rows
have two values. Each pair of win counts compares trial pbrs with baseline
pbrs on CPU and wall time. [Helper samples](size.json) · [Plain loop samples](loop.json)

For a fresh run with the pinned revision available, use
`bash docs/evidence/unknown-size-20261212/reproduce.sh`. It prints a scratch
directory containing both `comparison.json` files, builds and trace listings.
This local run used Linux x86-64, Rust 1.100.0, thin LTO, one codegen unit,
protoc 35.1, Python 3.12, GNU objdump and Valgrind 3.24.0. The generated
`codec_cases.rs` had SHA-256
`1c5448b126cda2b626c1ca110e6fec3980245a7daa6daac07431ce6f871ca42f`
in every build.

Each trial rotated a seeded random order over four rounds on each of three
logical CPUs. Every process warmed up with 64 operations. Timing runs used
524,288 edits, 2,097,152 for sizing, or 65,536 for the two large unknown
suffixes. Separate counting binaries repeated 1,024 operations twice.
[Instruction profiles](../owned-instructions-20261212/profile.py) subtract
102,400 operations from 204,800. Unknown-field counts subtract 1,024 from
2,048. These samples cover a shared host and a small generated schema.
There are no independent-host, RPC, tail latency or conformance claims.
