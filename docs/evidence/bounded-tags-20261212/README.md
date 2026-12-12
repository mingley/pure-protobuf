# Reading non-minimal protobuf field tags

**PK-04j · December 12, 2026 · [decoder change](https://github.com/mingley/pure-protobuf/commit/28f0cbf26eb2aa2f2f6952996039384e3ea6a5da).**
A producer can encode field 1 and the integer 7 as `08 07` or as
`88 00 07`. The second form uses two bytes for the same tag. pbrs now
reads both. The ordinary encoder writes the shorter tag.

**For existing applications**, a complete tag previously rejected for
using redundant bytes can now reach a handler. This includes unknown
fields and typed extensions. The key must still fit in 32 bits and use
at most five bytes. Truncation, field number zero and mismatched group
endings still fail. Value varints keep their own width rules.

The change is in [`decode_tag`](../../../src/wire.rs). Existing generated
Rust parsers call that runtime function. No new code generation option
or dependency is required.

## Forwarding a lazy child

Re-encoding a message does not guarantee a unique byte sequence. In a
downstream consumer of `TestAllTypesProto3` at [`ba52f30`](https://github.com/mingley/pure-protobuf/commit/ba52f305101f9833244a0da51f73d06a879e0446),
field 18 contained a child whose field 1 held 7. A read-only getter
left the child's two-byte tag intact. After editing that field the
writer used a single byte. The length prefix changed with it.

| Operation | Bytes |
| --- | --- |
| Parse, read `optional_nested_message().a()`, serialize | `92 01 03 88 00 07` |
| Set `a` to 9 on the mutable child, serialize | `92 01 02 08 09` |

Try this with a checkout that includes the decoder change.

```rust
use pbrs::gencode::TestAllTypesProto3;
use pbrs::{Parse, Serialize};

fn main() {
    let input = [0x92, 1, 3, 0x88, 0, 7];
    let mut message = TestAllTypesProto3::parse(&input).unwrap();
    assert_eq!(message.optional_nested_message().a(), 7);
    assert_eq!(message.serialize().unwrap(), input);
    message.optional_nested_message_mut().set_a(9);
    assert_eq!(message.serialize().unwrap(), [0x92, 1, 2, 8, 9]);
}
```

In the same probe, the integer map in field 56 re-encoded its entry
with minimal key and value tags. Both shapes round-tripped their
values with tag widths one through five and rejected the six-byte and
truncated controls on Rust 1.85 and 1.100. Keep the input buffer for
exact forwarding. See [how to choose a storage profile](../../guides/codegen.md).

## Verify the behavior

Run these commands from the repository root with `protoc` on `PATH`.

```sh
cargo test --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml --test repeated_wire
cargo run --locked --manifest-path tests/proof/repeated_tag/Cargo.toml
cargo test --locked -p pbrs --test plugin edition2024_selected_int32_extensions_generated_consumer -- --exact
```

The Rust tests check both packed and individual values, cursor positions,
field-number boundaries, typed extension reads and reserialization.
The [wire tests](../../../src/wire.rs) cover every truncated prefix of
a two- through five-byte encoding, an overflowing fifth byte, a six-byte
tag and field zero. The [generated group test](../../../tests/runtime.rs)
checks the field after a non-minimal end tag and rejects the wrong
group number.

### Compare against Google and Prost

The [original comparison](../nonminimal-tags-20261212/README.md)
records what failed before this change. Its historical [table](../nonminimal-tags-20261212/results.tsv)
remains available. Use [check_peers.py](check_peers.py) on this revision.
Follow the [native toolchain setup](../nonminimal-tags-20261212/README.md#run-the-comparison),
then run these commands from the root.

```sh
export PATH="$PROTOBUF_PREFIX/bin:$PATH"
export PROTOC="$PROTOBUF_PREFIX/bin/protoc"
export LD_LIBRARY_PATH="$PROTOBUF_PREFIX/lib:${LD_LIBRARY_PATH:-}"
work=$(mktemp -d)
bash docs/evidence/nonminimal-tags-20261212/build_peers.sh "$work/peers"
python3 -B docs/evidence/bounded-tags-20261212/check_peers.py "$work/peers"
```

Default generated, typed-extension, standalone dynamic and pooled dynamic
pbrs all match generated C++ 35.1 on the parse outcomes and output bytes
of all 33 cases. **Exactly 11 inputs changed on each path.** Direct upb
35.1 agrees on acceptance but preserves some original unknown-field bytes.
The Prost 0.14.4 wire comparison accepts the six-byte key and drops
unknown fields. Its equivalent packed lists use a derived message without
typed extension support.

The [native debug conformance runs](conformance.json) against Google's
v35.1 runner cover through Edition 2023. Two required runs and one
recommended run each passed 5,631 binary and JSON cases and 909 text
cases with no skips. The Edition 2024 extension checks are separate.

## Cost on canonical inputs

**Local dev-loop.** The old decoder recomputed a tag's shortest length
after decoding. The new decoder checks the number of bytes consumed
against the five-byte limit. Both retain the single-byte fast path.

We measured the same pbrs operations before and after on one Linux
x86-64 AMD EPYC 9V74 host. The two- and five-byte key loops improved
in both captures. **Whole-message results varied.** The initial run
lost time on packed16 and unpacked1. The longer run lost time on
scalar1 and packed1. No row lost more than 1% in both captures.
Allocation counts and requested bytes stayed unchanged. This test
does not measure a speed ratio against Prost, another kernel or gRPC.

| Operation | Base ns | New ns | CPU ratio | Repeat | Wall ratio | Repeat | Ir old/new | Calls old/new | Requested bytes old/new |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| key1 | 1.53 | 1.47 | 1.032× | 1.0158× | 1.026× | 1.0224× | 24/23 | 0/0 | 0/0 |
| key2 | 2.68 | 2.22 | 1.185× | 1.2123× | 1.187× | 1.2176× | 51/39 | 0/0 | 0/0 |
| key5 | 6.25 | 4.97 | 1.250× | 1.2543× | 1.252× | 1.2445× | 123/96 | 0/0 | 0/0 |
| scalar1 | 92.97 | 92.57 | 1.004× | 0.9786× | 1.004× | 0.9762× | 931/931 | 0/0 | 0/0 |
| packed1 | 263.21 | 258.72 | 1.025× | 0.9852× | 1.023× | 0.9852× | 2908/2897 | 4/4 | 752/752 |
| packed16 | 265.85 | 271.20 | 0.988× | 1.0001× | 0.993× | 1.0006× | 3039/3028 | 4/4 | 864/864 |
| unpacked1 | 251.69 | 256.84 | 0.974× | 1.0009× | 0.974× | 1.0012× | 2553/2542 | 3/3 | 728/728 |
| unpacked16 | 344.49 | 340.95 | 1.015× | 1.0021× | 1.015× | 0.9989× | 4919/4758 | 4/4 | 856/856 |

[The driver](operations.rs) decodes keys of 1, 2 or 5 bytes directly.
The other operations parse a fresh owned `TestAllTypesProto3`, read
field 1 or sum all values of field 76, then drop the message. The number
after packed or unpacked is the item count. These controls use canonical
input so that both versions accept the same bytes.

Times are initial median CPU nanoseconds per operation. Ratios are
medians of paired base/new times, so larger than one favors the new
code. Each capture alternates build order over 16 shuffled blocks.
The repeat quadruples iterations per sample. A separate build counts
allocations and reallocations. Callgrind instructions per operation
subtract the 500-iteration window from the 1,000-iteration window and
divide by 500. The [before](profiles/base.svg) and
[after](profiles/bounded.svg) profiles cover the 1,000-operation window
for 16 unpacked values. [Run metadata](samples/runs.json) includes binary
hashes and cgroup counters. The runs used logical CPU 4 with no recorded
throttling. They repeat the same release links and do not cover Arm.

## Replay the measurements

The first two commands check the archived data using Python 3.10 or newer.
The final command builds both revisions and captures fresh data. It needs
the repository history, Rust 1.100.0, protoc 35.1 and Valgrind 3.24.0
with Callgrind on Linux. Add `--sources-only` after the output directory
to assemble and verify the driver without building or measuring.

```sh
here=docs/evidence/bounded-tags-20261212
python3 -B "$here/measure_tags.py" "$here/samples/first.csv.gz"
python3 -B "$here/measure_tags.py" "$here/samples/repeat.csv.gz" --long
work=$(mktemp -d)
bash "$here/replay.sh" "$work/run"
```

The [replay script](replay.sh) uses the locked codec benchmark manifest
and existing timing and allocation code. Only `src/wire.rs` changes
between builds. The shared manifest includes Prost, which this pbrs-only
driver leaves unused.
