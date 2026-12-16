# Mixed UTF-8 policy with Google-generated Rust messages

[`33901a6`](https://github.com/mingley/pure-protobuf/commit/33901a6f3ac77be00c52ca1853caa2cbdd6f39ab) · December 16, 2026 · protoc 35.1 · Edition 2023

| Agreement with Google Rust and direct C upb | `d42169f` | New runtime |
| --- | ---: | ---: |
| [Binary parse and round trip](wire.csv) | 52/54 | 54/54 |
| [Per-field decisions](typed.csv) | 56/72 | 72/72 |

For a declared string that requires verification, the kernel now rejects
invalid UTF-8 even if another string in the same message allows arbitrary
bytes. Both peers reject `0a 01 ff` and `1a 01 ff` in the mixed fixture.
Their unchecked siblings keep accepting non-UTF-8 bytes. This comparison
covers binary parsing, including singular and repeated strings, with
the 4.35.1-release Google Rust crate and its C library.

The builder uses a shared, immutable validation table in the existing
`MiniField.sub` link **only for verified strings in mixed tables**.
Use `MiniTable::verifies_utf8` to query the policy. Only the builder's
link is recognized. The decoder does not dereference a string's link.
Uniform strings keep null links and use the table default. No registry,
new field or enum variant is needed.

The [ownership check](ownership-candidate.rs) moves the fields, replaces
the table at the same address and constructs the original public struct
literal. On x86-64 Rust 1.100, `MiniField` and `MiniTable` stayed 40
and 32 bytes. The [earlier field-flag prototype](../mixed-ownership/README.md)
broke that literal. The new unit tests also check mixed map keys and
values against opposite policies. Malformed MiniDescriptor handling and
other protobuf versions need separate qualification.

## Reproduce

From the repository root with protoc 35.1, Cargo, Python 3.12 and a C compiler,
run the [consumer replay](replay.sh). It checks out only the inputs it
needs in a new temporary directory. The reused harness labels the new
runtime `prototype` in `typed.csv` and `candidate` in `wire.csv`.

```sh
bash docs/evidence/kernel-utf8-20261207/field-policy/replay.sh
cargo test --locked -p pbrs --lib --test upb_kernel
cargo +1.85.0 check --locked -p pbrs --lib --no-default-features
```
