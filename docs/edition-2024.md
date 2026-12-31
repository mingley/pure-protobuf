# Edition 2024 reference

`pbrs` generates code for files that start with `edition = "2024";`. This page
lists the defaults, the changes from Edition 2023, and the limits of pbrs.

**On this page**

- [What is supported](#what-is-supported)
- [Defaults and overrides](#defaults-and-overrides)
- [Names, imports and visibility](#names-imports-and-visibility)
- [Keep source options](#keep-source-options-in-descriptor-sets)
- [Closed enums](#closed-enums)
- [Extensions](#extensions)
- [How it is tested](#how-it-is-tested)

<a id="1-executive-summary--architectural-scope"></a>
<a id="1-executive-summary-architectural-scope"></a>

## What is supported

Generated messages support every core feature in the table below. Two limits
apply: [extensions of messages from another crate](#extensions-of-messages-from-another-crate)
are not checked while parsing, and Google's conformance suite has no Edition
2024 cases yet, so support rests on [our own tests](#how-it-is-tested).

You need a `protoc` that knows the edition. The tests use 35.1 and 36.1.
Bindings from [Google's Rust generator](upb.md) are covered separately.

## Defaults and overrides

Only naming and visibility changed from Edition 2023. The
[definitions](https://github.com/protocolbuffers/protobuf/blob/35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03/src/google/protobuf/descriptor.proto#L1049-L1203)
come from Google. The closest setting wins: a field can select `VERIFY` in a
file that sets `NONE`.

| Feature | Default | Set it on |
| --- | --- | --- |
| [`field_presence`](#field_presence) | `EXPLICIT` | File, field |
| [`enum_type`](#enum_type) | `OPEN` | File, enum |
| [`repeated_field_encoding`](#repeated_field_encoding) | `PACKED` | File, field |
| [`utf8_validation`](#utf8_validation) | `VERIFY` | File, field |
| [`message_encoding`](#message_encoding) | `LENGTH_PREFIXED` | File, field |
| [`json_format`](#json_format) | `ALLOW` | File, message, enum |
| [`enforce_naming_style`](#enforce_naming_style) | `STYLE2024` | Any declaration |
| [`default_symbol_visibility`](#default_symbol_visibility) | `EXPORT_TOP_LEVEL` | File |

<a id="field_presence"></a>
**`field_presence`.** With `EXPLICIT`, a single value can store a zero that was
set on purpose. `IMPLICIT` leaves defaults out of the encoded message. Use
`LEGACY_REQUIRED` for a required field.

<a id="enum_type"></a>
**`enum_type`.** An `OPEN` enum keeps numbers it does not know. A `CLOSED` enum
sends them to the [unknown fields](#closed-enums). The declaration of the enum
decides, wherever the enum is used.

<a id="repeated_field_encoding"></a>
**`repeated_field_encoding`.** `PACKED` writes one length for the whole list.
`EXPANDED` writes a tag for each element. Readers accept both.

<a id="utf8_validation"></a>
**`utf8_validation`.** With `VERIFY`, a string that is not valid UTF-8 fails
parsing. `NONE` allows any bytes. String keys and values of a map follow the
setting too.

<a id="message_encoding"></a>
**`message_encoding`.** `DELIMITED` writes a nested message between a pair of
group tags instead of a length.

<a id="json_format"></a>
**`json_format`.** You can read the effective setting from a `DescriptorPool`,
including `LEGACY_BEST_EFFORT`.

<a id="enforce_naming_style"></a>
**`enforce_naming_style`.** Use `STYLE_LEGACY` to keep names that break the
[style rules](#names-imports-and-visibility).

<a id="default_symbol_visibility"></a>
**`default_symbol_visibility`.** By default, other files can use top-level
messages and enums but not nested ones.

The test schemas show [defaults](../tests/fixtures/edition2024/proto/defaults.proto),
[overrides](../tests/fixtures/edition2024/proto/overrides.proto) and
[inheritance](../tests/fixtures/edition2024/proto/inheritance.proto).

## Names, imports and visibility

**Names.** Use `TitleCase` for messages, enums, services and methods. Use
`lower_snake_case` for fields and oneofs, and `UPPER_SNAKE_CASE` for enum
values.

**Visibility.** Write `export` or `local` before a message or enum to override
the default. `EXPORT_ALL` and `LOCAL_ALL` set one default for every type.
[`STRICT`](https://github.com/protocolbuffers/protobuf/blob/35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03/src/google/protobuf/symbol_checker.cc#L98-L209)
makes every type local and forbids exporting nested types. The one exception is
an exported enum in a local top-level message that reserves exactly `1 to max`.

**Imports.** You can use a type from another file if you import that file
directly, or through a chain of public imports. `import option` gives you the
options of a file without its other types.

**Removed syntax.** `import weak`, `optional`, `required` and `group` are errors.
See the [rejected schemas](../tests/fixtures/edition2024/rejected/README.md).

## Keep source options in descriptor sets

Ordinary descriptor sets can lose naming and visibility settings. Without
`STYLE_LEGACY`, for example, `DescriptorPool` can reject a name that `protoc`
accepted. Pass `--include_imports --retain_options` to `protoc`.

In a build script, call `config.protoc_arg("--retain_options")` before
compiling. Imports are included already.

The plugin receives files with those options removed. The descriptor it embeds
can therefore report `EXPORT_TOP_LEVEL` for a `STRICT` file. If you need the
original setting at runtime, load a descriptor set that kept it.

<a id="exclusions-blocking-a-full-2024-claim"></a>

## Closed enums

If a single field receives a number that its closed enum does not declare, the
number goes to the unknown fields. An earlier valid value stays. Lists and maps
behave as follows, in generated and dynamic messages.

| Input | What happens |
| --- | --- |
| A list with an unknown number | Known values keep their order. The unknown number moves to the unknown fields, so its position changes when you encode again. |
| A map entry with an unknown value | The whole entry moves to the unknown fields. An existing value for the key stays. |

A reader with an open enum can therefore see different values after a message
has passed through a reader with a closed one.

Implementations differ in rare inputs. If one map entry holds an unknown value
and then a known one, pbrs keeps the rejected entry, and C++ 36.1 uses the last
known value. For the number `0x100000002`, C++ 36.1 writes `2`, and upb 7.36.1
keeps the full number. See the
[nine reference inputs](../tests/fixtures/edition2024/README.md#python-upb-peer-and-the-repeatedmap-closed-codegen-gap).

<a id="53-generated-code-extension-status"></a>

## Extensions

Each extension gets a typed [`ExtensionId` constant](guides/reflection.md#typed-extensions),
for every field type and for repeated extensions. This needs `pbrs` 0.3.
Version 0.2.4 supports `int32` only.

An extension that is not set reads as its declared default. Setting it to that
value still marks it as set. Clearing it restores the default.

If a message and its extensions are generated together, the message stores them
as fields. Parsing rejects malformed ones and checks required fields inside
them. JSON and text use the full name in brackets.

### Extensions of messages from another crate

Such a message keeps your extensions in its unknown fields. Reading one uses the
last record with the right number and type, and merges the records of a message.
Editing a repeated extension writes its records in the declared encoding, so
the bytes can change. These limits apply:

- Parsing does not check them. A malformed one stays an unknown field, where
  Google's parser rejects the message.
- Required fields inside them are not checked.
- JSON and text output leave their names out. Use a
  [dynamic message](guides/reflection.md#lists-and-extensions-at-runtime) for
  those.

<a id="verify-support"></a>

## How it is tested

Google's v35.1 conformance suite runs 6,540 cases with the maximum edition set to
2023 and to 2024. None of them declares Edition 2024, so a pass
[does not prove support](https://github.com/mingley/pure-protobuf/blob/770d5d517f6d66dfc16f949641f1fa327c694e0a/docs/evidence/edition-2024-import-option-20261207/README.md).

These tests cover the edition itself:

- [Schemas and encoded messages](../tests/fixtures/edition2024/README.md) checked
  against C++ and Python.
- [Generated code tests](../tests/plugin.rs).
- [Extension cases](../v4_parity/native_cases/case_extensions.rs), run with
  [both ways of storing extensions](../v4_parity/native/tests/extension_records.rs).
  Google's own [shared extension test](../vendor/google/rust-tests/shared/extensions_test.rs)
  contains no cases.

Run them from the repository root:

```sh
cargo test --locked -p pbrs --test dynamic --test plugin edition2024
cargo test --locked -p pbrs --test extensions
python3 -B -m unittest tests.fixtures.edition2024.test_reference
```

With `libprotoc 36.1` on `PATH`, also check that rejected schemas fail and that
the preview descriptor regenerates to the same bytes.

```sh
cargo test --locked -p pbrs --test plugin edition2024 -- --ignored
```

## Next steps

- [Use typed extensions](guides/reflection.md#typed-extensions).
- [Set up code generation](guides/codegen.md).
- [See the full implementation status](status.md).
