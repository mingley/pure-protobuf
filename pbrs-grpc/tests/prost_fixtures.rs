//! Consumer-crate prost-build + native pbrs-grpc prost stub fixtures.

#![cfg(feature = "prost")]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests write and run fixture crates synchronously"
)]

use std::path::Path;
use std::process::Command;

#[test]
fn prost_helloworld_native_stubs_compile_and_run() {
    run_fixture(
        "prost-helloworld-native",
        Some("helloworld/helloworld.proto"),
        include_str!("fixtures/prost/helloworld_native.rs"),
        "prost helloworld ok",
    );
}

#[test]
fn prost_routeguide_native_stubs_compile() {
    run_fixture(
        "prost-routeguide-native",
        Some("routeguide/route_guide.proto"),
        include_str!("fixtures/prost/routeguide_native.rs"),
        "prost routeguide ok",
    );
}

#[test]
fn tonic_prost_client_interops_with_native_prost_server() {
    run_fixture(
        "prost-tonic-client-interop",
        None,
        include_str!("fixtures/prost/tonic_client_native.rs"),
        "tonic interop ok",
    );
}

fn run_fixture(package: &str, proto: Option<&str>, main_rs: &str, want_stdout: &str) {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = manifest.parent().expect("repo root");
    let dir = manifest
        .join("target")
        .join(format!("prost-fixture-{package}-{}", std::process::id()));
    let _removed = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), main_rs).unwrap();

    let extra = if let Some(proto) = proto {
        std::fs::write(dir.join("build.rs"), prost_build_script(proto)).unwrap();
        r#"[build-dependencies]
pbrs = { path = "../../.." }
prost-build = "0.14""#
    } else {
        r#"tonic = { version = "0.14", default-features = false, features = ["transport", "codegen"] }
tonic-prost = "0.14""#
    };
    std::fs::write(
        dir.join("Cargo.toml"),
        format!(
            r#"[package]
name = "{package}"
version = "0.0.1"
edition = "2021"
[workspace]
[dependencies]
pbrs-grpc = {{ path = "../..", features = ["prost"] }}
prost = "0.14"
tokio = {{ version = "1", features = ["rt-multi-thread", "macros", "net"] }}
{extra}
"#
        ),
    )
    .unwrap();

    // Source trees are separate. Cargo locks the shared target and reuses
    // dependency builds across these fixtures and the Tonic tests.
    let output = Command::new("cargo")
        .args(["run", "--quiet"])
        .current_dir(&dir)
        .env(
            "CARGO_TARGET_DIR",
            repo.join("target/integration-consumers"),
        )
        .output()
        .expect("cargo run fixture");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains(want_stdout),
        "{package} exited with {}, expected {want_stdout:?}\nstdout:\n{stdout}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn prost_build_script(proto: &str) -> String {
    format!(
        r#"fn main() {{
    let fixture_dir = std::path::Path::new("../../tests/fixtures/compat");
    let proto = fixture_dir.join("{proto}");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let fds = out.join("prost-fixture.fds");
    let mut prost = prost_build::Config::new();
    prost.file_descriptor_set_path(&fds);
    prost.compile_protos(&[proto.as_path()], &[fixture_dir])
        .expect("prost-build codegen");
    pbrs::codegen::prost_stubs::compile_descriptor_set(&fds, &["{proto}"], &out)
        .expect("pbrs prost stubs");
}}
"#
    )
}
