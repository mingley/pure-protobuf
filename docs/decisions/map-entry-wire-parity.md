# Default-valued map-entry wire parity (PK-30)

**Open for maintainer review.** The generated pbrs and Prost bindings
recover the same map values, but they can write different numbers of bytes.
The shipping serializer and the equal-wire timing gate are unchanged.

## Reproduce the difference

Use [the diagnostic at d514ac6](https://github.com/mingley/pure-protobuf/commit/d514ac68eb2a44c8b4f0aafde44cb709b52bc0fd) or later.
From the repository root, run the [standalone consumer](../../bench/devloop/adoption/README.md#compare-default-map-entries).
The comparison uses the same generated `MapHeavy` type and fully read
request preparation as the RPC harness. It does no networking or timing.

```sh
cargo run --locked --manifest-path bench/devloop/adoption/Cargo.toml \
  --bin rpc-inventory -- --map-defaults
cargo test --locked --manifest-path bench/devloop/adoption/Cargo.toml \
  --test map_defaults
```

Read `fixtures` first. The [original corpus](../../bench/devloop/adoption/src/corpus.rs)
uses `counts["count-0000"] = 0` and entity keys −4 through 3. The
[current RPC fixture](../../bench/devloop/adoption/src/rpc.rs) changes that
count to −1 and moves the entity at key 0 to key 4. All three read
checksums change between the two fixtures. Within each fixture both
implementations agree on all values and reads, including clones.

| Entries | Original Prost bytes | Original pbrs bytes | Current bytes per codec |
| ---: | ---: | ---: | ---: |
| 8 | 4,678 | 4,682 | 4,682 |
| 64 | 6,831 | 6,835 | 6,835 |
| 512 | 24,647 | 24,651 | 24,651 |

The pbrs lengths stay the same across the two workloads. Use the read
checksum and fixture name to identify a row. The [original inventory](../../bench/devloop/adoption/evidence/rpc-inventory.json)
still excludes three sizes × four profiles × two shapes from timing.
The [current inventory](../../bench/devloop/adoption/evidence/rpc-inventory-equal-wire.json)
covers different inputs. Its passing rows cannot replace those 24 results.

## Which bytes differ?

`wire_hex` isolates one map entry at a time, so iteration order cannot
affect the comparison. The [tests](../../bench/devloop/adoption/tests/map_defaults.rs)
check both bindings' exact output and use `protoc --decode` to compare the
resulting entries. With Rust 1.100.0, Prost 0.14.4 and the pbrs sources at
[5667310](https://github.com/mingley/pure-protobuf/commit/566731060e51a6bf6ddeca96962058353e47dbfd),
`protoc` 35.1 also re-encoded all six examples to the pbrs bytes.

| Single entry | Prost | pbrs and protoc 35.1 |
| --- | --- | --- |
| `counts["k"] = 0` | `0a030a016b` | `0a050a016b1000` |
| `entities[0]` with revision 1 | `1a0412021001` | `1a06080012021001` |
| `counts[""] = 0` | `0a00` | `0a040a001000` |
| `entities[1]` with an empty message | `1a020801` | `1a0408011200` |
| `values["k"]` with no oneof selected | `12030a016b` | `12050a016b1200` |
| `values["k"]` with boolean `false` selected | `12070a016b12020800` | `12070a016b12020800` |

The [generated writer](../../src/codegen/encode.rs) emits both subfields.
The extra `10 00` encodes the zero `sint64` value. The extra `08 00` encodes
the zero `int64` key. Together they explain all four bytes in each original
fixture. The entry lengths grow by two without changing varint width.
The [runtime writer](../../src/runtime/encode.rs) also emits the default key.

A zero-length map entry (`0a00`) still represents one key/value pair.
The last two rows show why an explicitly selected oneof needs separate
handling. [Protobuf's map guide](https://protobuf.dev/programming-guides/proto3/#maps)
explains the language-dependent behavior for omitted values. [Map wire
format](https://protobuf.dev/programming-guides/encoding/#maps) explains why
whole-message byte equality would also depend on entry order.

With protoc 35.1 and Python 3, repeat the independent re-encoding check
from the repository root. The integration test above checks decoded
equivalence. This extra step also checks the bytes emitted by protoc.

```sh
python3 - <<'PY'
import json, os, pathlib, subprocess
root = pathlib.Path("bench/devloop/adoption")
cli = ["cargo", "run", "--locked", "--manifest-path", root / "Cargo.toml",
       "--bin", "rpc-inventory", "--", "--map-defaults"]
examples = json.loads(subprocess.check_output(cli))["wire_hex"]
protoc = [os.environ.get("PROTOC", "protoc"), "-I", root / "proto"]
wkt = pathlib.Path("third_party/protobuf/src")
if (wkt / "google/protobuf/any.proto").exists():
    protoc.extend(["-I", wkt])
for name, encodings in examples.items():
    raw = bytes.fromhex(encodings["prost"])
    text = subprocess.check_output([*protoc, "--decode=adoption.MapHeavy", "adoption.proto"], input=raw)
    wire = subprocess.check_output([*protoc, "--encode=adoption.MapHeavy", "adoption.proto"], input=text)
    assert wire.hex() == encodings["pbrs"], name
    print(name, wire.hex())
PY
```

## Proposed implementation boundary

The proposal would omit default scalar keys and values while retaining
each outer entry. That would match the original Prost lengths and change
the pbrs bytes that matched protoc above. An empty message value needs
its own policy. Keep iteration and field ordering under PK-28. Cover both
generated sizing and writing and the runtime encoder. Preserve unknowns
and the established closed-enum behavior.

For proto2 enum-valued maps, test a legal zero-first enum and keep
[the nonzero-first schema](../evidence/kernel-map-defaults-20261207/nonzero.proto)
as a compiler rejection control. Pinned protoc 35.1 rejects it even when
a later enumerator is zero. Keep the separate [Google-generated kernel
checks](../evidence/kernel-map-message-defaults-20261207/README.md) for
message defaults and required fields.

The compatibility cost is changed serialized bytes for default-valued map
entries, which can affect byte-keyed caches, hashes and golden files. The
maintainer must review this policy before implementation. If accepted, file
a small implementation child that owns the exact emitter/runtime paths,
migration note, same-host before/after encode measurements and codegen,
original shared-consumer and pinned conformance checks. Do not close PK-30
without that child and the recorded review.

Acceptance must cover scalar key/value types, proto2 enum defaults, empty and
nonempty message values, explicit typed oneof defaults, and preservation of
the outer default/default map entry. Then regenerate the adoption inventory
and prove equal request/response lengths for all three sizes and all 24 RPC
cells. The existing codec baseline and blocked RPC evidence remain historical
records of their original source; they must not be rewritten as passes.
