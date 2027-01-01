# Google v4 API parity

These crates compile the same application code against Google's `protobuf`
crate, against Google's generated code on the pbrs kernel, and against native
pbrs bindings. A difference in the public API shows
up as a build error, and a difference in behaviour as a failed test.

- `google/` uses Google's generator and the published `protobuf` crate.
- `rust_out/` uses Google's generator, `prepare_rust_out` and the
  [pbrs kernel](../docs/upb.md) in place of C upb.
- `native/` uses pbrs under the name `protobuf`.
- [Google's `rust/test/shared` suites](../vendor/google/rust-tests/shared) run
  in all three without edits to their tests.
- `cases/` holds local tests for behaviour that those suites skip, such as
  closed enums in collections. Its schema is `proto/parity.proto`. Random edit
  programs in `case_model.rs` compare every message with a plain Rust model.
- `memory.rs` holds the memory limits. It counts every `malloc` of the process,
  so C and Rust kernels are measured alike. It needs glibc.
- `native_cases/` holds tests that need more than Google's generator emits.
  protoc 36.2 has no extension constants for Rust.

Put protoc 36.2 on `PATH`, then run each crate.

```sh
cargo test --locked --manifest-path v4_parity/google/Cargo.toml
cargo test --locked --manifest-path v4_parity/rust_out/Cargo.toml
cargo test --locked --manifest-path v4_parity/rust_out/Cargo.toml --features fixed-kernel
cargo test --locked --manifest-path v4_parity/native/Cargo.toml
```

`suites.rs` lists the suites that are left out and why.

The [other suite for the kernel](../scripts/test-rust-out-shared.sh) runs
Google's tests on protoc 35.1 output and covers nesting limits in more detail.

## Differences

A case that expects another result on one target names it, so a change in
behaviour fails the test. **C upb** is Google's crate 4.36.2. **Fixed** is the
new pbrs kernel, which gives each field a fixed offset.

| What | C upb | pbrs kernel | Native | Fixed |
| --- | --- | --- | --- | --- |
| A required field arrives in the second half of a split child | Error | Accepted | Accepted | Accepted |
| Write 100 nested messages, which all of them can read | Error | Error | Accepted | Accepted |
| A mutable accessor replaces another member of a oneof | Keeps the old one, or aborts in a debug build | Selects the new one | Selects the new one | Selects the new one |
| Write a parsed message that did not change | Canonical | Canonical | Canonical | Canonical, but fields can keep the order of the input |

### Memory after many edits

These loops replace a value again and again in one message. **Grows** means
that the replaced values stay in memory until the whole message is dropped.

| Replaced in a loop | C upb | pbrs kernel | Native | Fixed |
| --- | --- | --- | --- | --- |
| Numbers in a list | Steady | Steady | Steady | Steady |
| Strings, alone, in a list or in a map | Grows | Steady | Steady | Steady |
| Child messages, alone, in a list, map or oneof | Grows | Grows | Steady | Steady |
| Everything, by `clear` or a new parse through a mutable proxy | Grows | Grows | Steady | Steady |
| Everything, by a new parse into the owned message | Grows | Steady | Steady | Steady |
| A clone that replaces the original | Steady | Steady | Steady | Steady |

### Memory for hostile input

The most bytes held to parse, edit and write 1 MiB of input, for each byte of
input. The test fails if one goes above its limit or far below it.

| Input | C upb | pbrs kernel | Native | Fixed |
| --- | ---: | ---: | ---: | ---: |
| Empty messages in a list | 39 | 94 | 41 | 47 |
| Empty messages of a type with 70 fields | 303 | 94 | 397 | 412 |
| Map entries with an empty message | 111 | 46 | 233 | 143 |
| Empty strings in a list | 19 | 17 | 33 | 10 |
| Packed one-byte numbers | 35 | 34 | 19 | 27 |
| One-byte numbers with their own tags | 11 | 10 | 6 | 6 |
| The same map entry | 12 | 28 | 0 | 1 |
| Unknown fields | 4 | 32 | 32 | 2 |
| Changing members of a oneof | 2 | 28 | 0 | 7 |

Two bytes of input can make an empty message, so the most is half the size of
the largest message type. The fixed kernel refused such input at first, which
the other kernels accept. Now it has no limit of its own either.

A native list field takes 32 bytes inside its message. It took 8 before
[small builds got faster](../docs/evidence/small-builds-20261231/), and the
first three rows were 29, 301 and 177. Limit the message size if you accept
input from strangers.

## Add a kernel

Run `rust_out/` on another kernel with a Cargo feature that passes through to
pbrs, such as `fixed-kernel = ["protobuf/fixed-kernel"]`. Give it a variant in
`target.rs` if it differs from the current one. The cases need no other change.
