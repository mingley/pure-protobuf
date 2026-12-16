//! Generate tonic TestService stubs for the tonic 0.14 side of the bench.
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "build.rs"
)]

use std::path::PathBuf;

fn main() {
    // The bench has its own workspace and version. Pin the crates actually
    // selected by its lockfile, including the exact registry patch release.
    println!("cargo:rerun-if-changed=Cargo.lock");
    for (name, key) in [
        ("pbrs", "RPC_BENCH_PBRS_VERSION"),
        ("pbrs-grpc", "RPC_BENCH_PBRS_GRPC_VERSION"),
        ("tonic", "RPC_BENCH_TONIC_VERSION"),
    ] {
        let package = format!("name = \"{name}\"");
        let versions: Vec<_> = include_str!("Cargo.lock")
            .split("[[package]]")
            .filter(|entry| entry.lines().any(|line| line == package))
            .flat_map(str::lines)
            .filter_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"'))
            .collect();
        let [version] = versions.as_slice() else {
            panic!("expected exactly one {name} version in rpc-bench/Cargo.lock");
        };
        println!("cargo:rustc-env={key}={version}");
    }

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let proto_dir = manifest.join("../proto");
    let testing = proto_dir.join("grpc/testing/test.proto");
    pbrs::codegen::Config::new()
        .emit_deps(true)
        .emit_tonic_stubs(true)
        .compile_protos(&[&testing], &[&proto_dir])
        .expect("tonic TestService codegen");

    // Both transports use the same prost messages and descriptor set.
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let descriptors = out.join("test-descriptors.bin");
    tonic_prost_build::configure()
        .file_descriptor_set_path(&descriptors)
        .compile_protos(&[&testing], &[&proto_dir])
        .expect("prost TestService codegen");
    pbrs::codegen::prost_stubs::compile_descriptor_set(
        &descriptors,
        &["grpc/testing/test.proto"],
        &out,
    )
    .expect("native prost TestService stubs");

    let bench_proto_dir = manifest.join("proto");
    let benchmark = bench_proto_dir.join("grpc/testing/benchmark_service.proto");
    let control = bench_proto_dir.join("grpc/testing/control.proto");
    let stats = bench_proto_dir.join("grpc/testing/stats.proto");
    let payloads = bench_proto_dir.join("grpc/testing/payloads.proto");
    let worker = bench_proto_dir.join("grpc/testing/worker_service.proto");

    pbrs::codegen::Config::new()
        .emit_deps(true)
        .emit_kernel_stubs(true)
        .compile_protos(
            &[&benchmark, &control, &stats, &payloads, &worker],
            &[&bench_proto_dir, &proto_dir],
        )
        .expect("kernel BenchmarkService codegen");
}
