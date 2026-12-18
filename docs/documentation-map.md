# Check a change

Run these commands from the repository root. Use the pinned Rust toolchain.
Install `protoc` for schema and guide tests.

| Change | First check |
| --- | --- |
| Core messages or wire format | `cargo test --locked -p pbrs --lib` |
| Google kernel | `cargo test --locked -p pbrs --no-default-features --lib --test upb_kernel` |
| gRPC | `cargo test --locked -p pbrs-grpc` |
| Tonic integration | `cargo test --locked -p protobuf-tonic` |
| Guides and examples | `cargo test --locked -p pbrs --test documentation --test onboarding` |
| Task dependencies | `python3 scripts/plan-lint.py` |
| Whole workspace | `cargo fmt --all -- --check` and `cargo test --locked --workspace` |

For wire changes, run the [Google conformance suite](../scripts/conformance.sh).
For transport changes, include [gRPC peer tests](../scripts/grpc-interop.sh)
and the [negative HTTP/2 cases](../tests/interop/README.md).
Review [unsafe invariants](unsafe-invariants.md) before changing ownership
or pointer lifetimes.

Use `cargo doc --workspace --no-deps --open` for local APIs and
[docs.rs](https://docs.rs/pbrs) for published versions.
The [guides](README.md) cover usage. The [architecture](architecture.md)
shows where to start reading code.

[Benchmark commands](benchmarks/running.md) · [Profiling](profiling.md) · [Release checks](release-readiness.md)
