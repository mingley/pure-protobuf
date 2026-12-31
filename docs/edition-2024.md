# Protocol Buffers Edition 2024

<a id="1-executive-summary--architectural-scope"></a>
<a id="1-executive-summary-architectural-scope"></a>

`protoc-gen-pbrs` accepts `edition = "2024";` and advertises maximum edition
`1001`. Generated messages support all core features below. The
[extension limits](#extensions) cover messages that another crate generates.
[Google-generated Rust](upb.md) uses a separate kernel.

## Defaults and overrides

The [upstream feature definitions](https://github.com/protocolbuffers/protobuf/blob/35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03/src/google/protobuf/descriptor.proto#L1049-L1203)
set the defaults. Only naming and visibility change from Edition 2023.
The [descriptor reader](../src/dynamic.rs) starts with edition defaults,
then applies file and enclosing declarations before the nearest legal
override. For example, a field can select `VERIFY` under a file-wide
`NONE`. An enum's declaration determines whether it is closed wherever
that type is used.

| Feature | Default | Where to override | Effect |
| --- | --- | --- | --- |
| `field_presence` | `EXPLICIT` | File, field | A singular scalar can store an explicit zero. `IMPLICIT` elides default values. Use `LEGACY_REQUIRED` for a required field. |
| `enum_type` | `OPEN` | File, enum | Undeclared numbers remain field values. `CLOSED` sends them to unknown fields. |
| `repeated_field_encoding` | `PACKED` | File, field | Packable scalars share a length prefix. `EXPANDED` writes a tag per element. Readers accept both forms. |
| `utf8_validation` | `VERIFY` | File, field | A malformed string fails parsing. `NONE` permits arbitrary bytes. String map keys and values use the entry fields' policies. |
| `message_encoding` | `LENGTH_PREFIXED` | File, field | `DELIMITED` uses a matching pair of group tags. |
| `json_format` | `ALLOW` | File, message, enum | The pool exposes the effective setting, including `LEGACY_BEST_EFFORT`. |
| `enforce_naming_style` | `STYLE2024` | All declaration kinds below | Use `STYLE_LEGACY` to retain existing names. |
| `default_symbol_visibility` | `EXPORT_TOP_LEVEL` | File | Top-level messages and enums are exported. Nested types are local. |

See [defaults](../tests/fixtures/edition2024/proto/defaults.proto),
[overrides](../tests/fixtures/edition2024/proto/overrides.proto) and
[inheritance](../tests/fixtures/edition2024/proto/inheritance.proto).
The reader rejects unsupported core feature values, targets and wire
types. It skips length-delimited language features at tags 1000–1004.

## Names, imports and visibility

- Use `TitleCase` for messages, enums, services and RPC methods,
  `lower_snake_case` for fields and oneofs, and `UPPER_SNAKE_CASE` for enum
  values. The naming feature also applies at file and extension-range scope.
- Explicit `local` and `export` on messages and enums override the file
  setting. Use `EXPORT_ALL` or `LOCAL_ALL` to set one default for all types.
  [`STRICT`](https://github.com/protocolbuffers/protobuf/blob/35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03/src/google/protobuf/symbol_checker.cc#L98-L209)
  defaults every type to local and forbids nested exports. The sole exception
  is an exported enum in a local top-level message that reserves exactly
  `1 to max` in one range.
- A type from another file must be visible through a direct import or a
  public import chain. [Option-only imports](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/edition-2024-import-option-20261207/README.md)
  supply options without exposing ordinary types. See the [rejected schemas](../tests/fixtures/edition2024/rejected/README.md)
  for removed syntax such as `import weak`, `optional`, `required` and `group`.

**Keep source options when building descriptor sets.** Ordinary descriptor
sets can lose naming and visibility overrides. For example, stripping
`STYLE_LEGACY` can cause the pool to reject a previously accepted name.
Pass `--include_imports --retain_options` to protoc. In a build script,
[`Config::compile_protos`](../src/codegen/config.rs) includes imports by
default. Call `config.protoc_arg("--retain_options")` before compilation
to keep source options.

The plugin reads [`proto_file`](https://github.com/protocolbuffers/protobuf/blob/35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03/src/google/protobuf/compiler/plugin.proto#L52-L76).
For files requested for generation, protoc strips source options from that
list. The plugin's embedded descriptor can consequently report
`EXPORT_TOP_LEVEL` for a `STRICT` file. Use a retained descriptor set when
you need the original setting at runtime.

<a id="exclusions-blocking-a-full-2024-claim"></a>

## Closed enums

For a singular closed enum, an undeclared number goes into the unknown
fields and leaves any earlier known value intact. Native bindings and
[DynamicMessage](../tests/dynamic.rs) treat collections as follows.

| Input | What survives parsing and reserialization |
| --- | --- |
| Packed or expanded repeated field | Known values stay in order. Unknown numbers become individual unknown varints, so their positions can change. |
| Map entry with an unknown value | The parent retains the entire entry payload as an unknown field. An existing typed value for the key survives. |
| One entry with an unknown value followed by a known one | pbrs retains the rejected entry intact. C++ 36.1 uses the last known value. The tested Python/upb readers can reorder fields in the retained entry. |

An open-enum reader can therefore observe a different value after a
closed-reader round trip. The [nine reference inputs](../tests/fixtures/edition2024/README.md#python-upb-peer-and-the-repeatedmap-closed-codegen-gap)
also show why byte comparisons alone are insufficient. For example, C++
36.1 rewrites the unknown number `0x100000002` as `2`, while upb 7.36.1
retains the wider integer.

<a id="53-generated-code-extension-status"></a>

## Extensions

The generator emits an [`ExtensionId` constant](guides/codegen.md#read-and-write-typed-extensions)
for every extension: scalars, strings, bytes, enums, messages, delimited
messages and repeated fields, declared in any file. This is on main.
Published `pbrs 0.2.4` supports `int32` only. protoc 36.2 emits no
extension constants for Rust. The API here follows Google's
[`ExtensionId`](https://docs.rs/google-protobuf/latest/google_protobuf/)
and its generated-code guide.

An absent extension returns its declared or type default. Setting that same
value establishes presence. Clearing it restores the default.

A message generated together with its extensions stores them as fields.
Parsing rejects malformed payloads and missing required fields inside them,
and JSON and text use the bracketed full names.

A message from another crate keeps the records among its unknown fields. A
singular read uses the last record that matches the field number, wire type
and declared type. Records of a message extension merge. An edited repeated
extension writes its records in the declared encoding, so the wire bytes can
change. These limits apply:

- Parsing doesn't validate the payloads. A malformed one stays an unknown
  field, where Google's parser rejects the message.
- Required fields inside an extension are not checked.
- JSON and text output leave out the extension names. Use a `DescriptorPool`
  and a `DynamicMessage` for those. The
  [repeated extension example](guides/codegen.md#read-and-append-a-repeated-extension)
  reads mixed packed and expanded records.

## Verify support

The [v35.1 conformance runner](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/edition-2024-import-option-20261207/README.md)
requests the same 6,540 cases at the 2023 and 2024 caps. None declares
Edition 2024. Use the [checked schemas and wire vectors](../tests/fixtures/edition2024/README.md)
and [generated consumer tests](../tests/plugin.rs) for this edition.
The pinned [Google shared extension test](../vendor/google/rust-tests/shared/extensions_test.rs)
contains no cases. The [native extension cases](../v4_parity/native_cases/case_extensions.rs)
use its companion schema and run with [both kinds of storage](../v4_parity/native/tests/extension_records.rs).

```sh
cargo test --locked -p pbrs --test dynamic --test plugin edition2024
cargo test --locked -p pbrs --test extensions
python3 -B -m unittest tests.fixtures.edition2024.test_reference
```

With `libprotoc 36.1` on `PATH`, also check rejected source files and
regenerate the preview descriptor for a byte comparison.

```sh
cargo test --locked -p pbrs --test plugin edition2024 -- --ignored
```
