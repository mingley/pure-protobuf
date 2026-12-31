# Check a change

This page tells contributors which tests to run before sending a change.
Run the commands from the repository root with the pinned Rust toolchain.
Schema and guide tests also need `protoc`.

## Start with the area you changed

| Change | Command |
| --- | --- |
| Messages or wire format | `cargo test --locked -p pbrs --lib` |
| Google kernel | `cargo test --locked -p pbrs --no-default-features --lib --test upb_kernel` |
| Native gRPC | `cargo test --locked -p pbrs-grpc` |
| Tonic adapter | `cargo test --locked -p protobuf-tonic -p protobuf-tonic-derive -p protobuf-tonic-build` |
| Guides and examples | `cargo test --locked -p pbrs --test documentation --test onboarding` |
| Task records | `python3 scripts/plan-lint.py` |

Before you finish, format and test the whole workspace:

```sh
cargo fmt --all -- --check
cargo test --locked --workspace
```

## Add a check for riskier changes

| If you changed | Also do this |
| --- | --- |
| How bytes are read or written | Run Google's [conformance suite](../scripts/conformance.sh) |
| The transport | Run the [gRPC peer tests](../scripts/grpc-interop.sh) and the [negative HTTP/2 cases](../tests/interop/README.md) |
| The fast codec for Prost messages | Compare it with Prost: `cargo test --locked --manifest-path tests/prost-swap/Cargo.toml` |
| Ownership or pointer lifetimes | Read the [unsafe invariants](unsafe-invariants.md) first |
| Something meant to be faster | [Run the benchmarks](benchmarks/running.md) before and after |

`scripts/conformance.sh` needs Linux, CMake and a C++ toolchain.
`scripts/grpc-interop.sh` needs Go and `protoc`.

## Read the API documentation

- For your checkout, run `cargo doc --workspace --no-deps --open`.
- For published versions, use [docs.rs](https://docs.rs/pbrs).

## Next steps

- [Architecture](architecture.md): where to start reading the code
- [Profiling](profiling.md): find out where time goes
- [Open work](../TODO.md): choose something to improve
- [Release checks](release-readiness.md): what must pass before publishing
