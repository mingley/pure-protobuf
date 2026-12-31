//! Generate `helloworld` and `grpc.testing` from bundled descriptor sets.
//!
//! The kernel's own services go through the same code generator users do, so a
//! regression in `emit_kernel_stubs` breaks this crate's build rather than
//! shipping quietly.
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "build.rs is a sync compile-time script; panic fails the build"
)]

use std::path::PathBuf;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(fuzzing)");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let proto_dir = manifest.join("proto");

    pbrs::codegen::Config::new()
        .emit_kernel_stubs(true)
        .include_source_info(true)
        .compile_descriptor_set(proto_dir.join("hello.fds"), &["hello.proto"], &[&proto_dir])
        .expect("codegen helloworld");

    pbrs::codegen::Config::new()
        .emit_kernel_stubs(true)
        .emit_deps(true)
        .include_source_info(true)
        .compile_descriptor_set(
            proto_dir.join("grpc_testing_test.fds"),
            &["grpc/testing/test.proto"],
            &[&proto_dir],
        )
        .expect("codegen grpc.testing");

    // `kv.Store` is only used by `tests/codegen.rs`. An integration test is a
    // separate crate, so compiling generated stubs there proves they resolve
    // `::pbrs_grpc` as an ordinary dependency rather than through the
    // `extern crate self` alias this crate uses internally.
    let kv_dir = manifest.join("tests/proto");
    pbrs::codegen::Config::new()
        .emit_kernel_stubs(true)
        .include_source_info(true)
        .compile_descriptor_set(kv_dir.join("kv.fds"), &["kv.proto"], &[&kv_dir])
        .expect("codegen kv.Store");

    pbrs::codegen::Config::new()
        .emit_kernel_stubs(true)
        .include_source_info(true)
        .compile_descriptor_set(kv_dir.join("extend.fds"), &["extend.proto"], &[&kv_dir])
        .expect("codegen demo.ext");

    pbrs::codegen::Config::new()
        .emit_kernel_stubs(true)
        .include_source_info(true)
        .compile_descriptor_set(
            proto_dir.join("health.fds"),
            &["grpc/health/v1/health.proto"],
            &[&proto_dir],
        )
        .expect("codegen grpc.health.v1");

    pbrs::codegen::Config::new()
        .emit_kernel_stubs(true)
        .include_source_info(true)
        .compile_descriptor_set(
            proto_dir.join("reflection.fds"),
            &["grpc/reflection/v1/reflection.proto"],
            &[&proto_dir],
        )
        .expect("codegen grpc.reflection.v1");

    pbrs::codegen::Config::new()
        .emit_kernel_stubs(true)
        .include_source_info(true)
        .compile_descriptor_set(
            proto_dir.join("channelz.fds"),
            &["grpc/channelz/v1/channelz.proto"],
            &[&proto_dir],
        )
        .expect("codegen grpc.channelz.v1");

    // google.rpc.Status and the standard error-detail messages. Compiled
    // separately so each FileDescriptorSet only pulls the WKT it imports
    // (Any vs Duration) and the two generated files can live in sibling
    // modules without duplicate `mod __gen`.
    pbrs::codegen::Config::new()
        .include_source_info(true)
        .compile_descriptor_set(
            proto_dir.join("status.fds"),
            &["google/rpc/status.proto"],
            &[&proto_dir],
        )
        .expect("codegen google.rpc.Status");

    pbrs::codegen::Config::new()
        .include_source_info(true)
        .compile_descriptor_set(
            proto_dir.join("error_details.fds"),
            &["google/rpc/error_details.proto"],
            &[&proto_dir],
        )
        .expect("codegen google.rpc error details");

    // ORCA load reports (A51/CH-06): the report message plus the
    // OpenRcaService OOB streaming service. Two descriptor sets because the
    // generated stubs address the report message by package path; the
    // `extern_path` below points that path at the message's own generated
    // module, included as `orca::proto` next to the stubs.
    pbrs::codegen::Config::new()
        .include_source_info(true)
        .compile_descriptor_set(
            proto_dir.join("orca_report.fds"),
            &["xds/data/orca/v3/orca_load_report.proto"],
            &[&proto_dir],
        )
        .expect("codegen xds ORCA report");
    pbrs::codegen::Config::new()
        .emit_kernel_stubs(true)
        .include_source_info(true)
        .extern_path(".xds.data.orca.v3", "crate::orca::proto")
        .compile_descriptor_set(
            proto_dir.join("orca.fds"),
            &["xds/service/orca/v3/orca.proto"],
            &[&proto_dir],
        )
        .expect("codegen xds ORCA");

    if std::env::var_os("CARGO_FEATURE_XDS").is_some() {
        compile_xds(&proto_dir);
    }
}

/// The trimmed Envoy v3 API behind the `xds` feature. Regenerate the
/// descriptor set with `scripts/gen-xds-fds.py`.
///
/// Each package compiles on its own and reaches the others by path, so the
/// generated code can live below `crate::xds::proto`.
fn compile_xds(proto_dir: &std::path::Path) {
    let packages = [
        "envoy.admin.v3",
        "envoy.config.cluster.v3",
        "envoy.config.core.v3",
        "envoy.config.endpoint.v3",
        "envoy.config.listener.v3",
        "envoy.config.rbac.v3",
        "envoy.config.route.v3",
        "envoy.extensions.clusters.aggregate.v3",
        "envoy.extensions.filters.common.fault.v3",
        "envoy.extensions.filters.http.fault.v3",
        "envoy.extensions.filters.http.rbac.v3",
        "envoy.extensions.filters.http.router.v3",
        "envoy.extensions.filters.network.http_connection_manager.v3",
        "envoy.extensions.filters.http.stateful_session.v3",
        "envoy.extensions.http.stateful_session.cookie.v3",
        "envoy.extensions.load_balancing_policies.client_side_weighted_round_robin.v3",
        "envoy.extensions.load_balancing_policies.least_request.v3",
        "envoy.extensions.load_balancing_policies.pick_first.v3",
        "envoy.extensions.load_balancing_policies.ring_hash.v3",
        "envoy.extensions.load_balancing_policies.round_robin.v3",
        "envoy.extensions.load_balancing_policies.wrr_locality.v3",
        "envoy.extensions.rbac.audit_loggers.stream.v3",
        "envoy.extensions.transport_sockets.tls.v3",
        "envoy.service.discovery.v3",
        "envoy.service.load_stats.v3",
        "envoy.service.status.v3",
        "envoy.type.http.v3",
        "envoy.type.matcher.v3",
        "envoy.type.v3",
        "google.api.expr.v1alpha1",
        "udpa.type.v1",
        "xds.type.matcher.v3",
        "xds.type.v3",
    ];
    for package in packages {
        let mut config = pbrs::codegen::Config::new();
        config
            .emit_kernel_stubs(true)
            .emit_json(false)
            .emit_text(false)
            .emit_reflection(false)
            .extern_path(".google.protobuf", "::pbrs::wkt")
            .extern_path(".google.rpc", "crate::pb::status_pb");
        for other in packages.iter().filter(|other| **other != package) {
            config.extern_path(
                format!(".{other}"),
                format!(
                    "crate::xds::proto::{}",
                    other.replace(".type.", ".r#type.").replace('.', "::")
                ),
            );
        }
        let file = format!("{}.proto", package.replace('.', "_"));
        config
            .compile_descriptor_set(proto_dir.join("xds/client.fds"), &[&file], &[proto_dir])
            .expect("codegen xDS client protos");
    }
}
