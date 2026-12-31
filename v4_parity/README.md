# Google v4 API parity

These crates compile the same application code against Google's `protobuf`
crate and against native pbrs bindings. A difference in the public API shows
up as a build error, and a difference in behaviour as a failed test.

- `google/` uses Google's generator and the published `protobuf` crate.
- `native/` uses pbrs under the name `protobuf`.
- [Google's `rust/test/shared` suites](../vendor/google/rust-tests/shared) run
  in both without edits to their tests.
- `cases/` holds local tests for behaviour that those suites skip, such as
  closed enums in collections. Its schema is `proto/parity.proto`.
- `native_cases/` holds tests that need more than Google's generator emits.
  protoc 36.2 has no extension constants for Rust.

Put protoc 36.2 on `PATH`, then run each crate.

```sh
cargo test --locked --manifest-path v4_parity/google/Cargo.toml
cargo test --locked --manifest-path v4_parity/native/Cargo.toml
```

`suites.rs` lists the suites that are left out and why.
