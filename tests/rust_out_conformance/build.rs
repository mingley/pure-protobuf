use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

// The upstream test program imports these names directly. Keep schemas with
// overlapping message names in distinct modules, as in the upstream build.
const SCHEMAS: &[(&str, &str)] = &[
    ("conformance_rust_proto", "conformance/conformance.proto"),
    (
        "test_messages_edition2023_rust_proto",
        "conformance/test_protos/test_messages_edition2023.proto",
    ),
    (
        "test_messages_edition_unstable_rust_proto",
        "conformance/test_protos/test_messages_edition_unstable.proto",
    ),
    (
        "test_messages_proto2_editions_rust_proto",
        "editions/golden/test_messages_proto2_editions.proto",
    ),
    (
        "test_messages_proto3_editions_rust_proto",
        "editions/golden/test_messages_proto3_editions.proto",
    ),
    (
        "test_messages_proto2_rust_proto",
        "google/protobuf/test_messages_proto2.proto",
    ),
    (
        "test_messages_proto3_rust_proto",
        "google/protobuf/test_messages_proto3.proto",
    ),
    ("wkt_any", "google/protobuf/any.proto"),
    ("wkt_duration", "google/protobuf/duration.proto"),
    ("wkt_empty", "google/protobuf/empty.proto"),
    ("wkt_field_mask", "google/protobuf/field_mask.proto"),
    ("wkt_struct", "google/protobuf/struct.proto"),
    ("wkt_timestamp", "google/protobuf/timestamp.proto"),
    ("wkt_wrappers", "google/protobuf/wrappers.proto"),
];

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let upstream = Path::new("../../third_party/protobuf");
    let protoc = env::var_os("PROTOC").expect("run scripts/conformance.sh --testee rust-out");
    println!("cargo:rerun-if-env-changed=PROTOC");
    println!("cargo:rerun-if-changed={}", Path::new(&protoc).display());
    println!("cargo:rerun-if-changed=../../vendor/google/SHA");
    let mapping = out.join("crate_mapping.txt");
    let entries: String = SCHEMAS
        .iter()
        .map(|(module, file)| format!("crate::{module}\n1\n{file}\n"))
        .collect();
    #[expect(clippy::disallowed_methods, reason = "synchronous Cargo build script")]
    fs::write(&mapping, entries).unwrap();

    let mut modules = String::new();
    for &(module, file) in SCHEMAS {
        let src = upstream.join("src");
        let input = if src.join(file).is_file() {
            src.join(file)
        } else {
            upstream.join(file)
        };
        println!("cargo:rerun-if-changed={}", input.display());
        let dest = out.join(module);
        fs::create_dir_all(&dest).unwrap();
        let status = Command::new(&protoc)
            .arg("-I")
            .arg(src)
            .arg("-I")
            .arg(upstream)
            .arg(format!("--rust_out={}", dest.display()))
            .arg(format!(
                "--rust_opt=experimental-codegen=enabled,kernel=upb,crate_mapping={}",
                mapping.display()
            ))
            .arg(file)
            .status()
            .expect("cannot run pinned protoc");
        assert!(status.success(), "protoc failed on {file}");
        let entry = dest.join(file).with_file_name("generated.rs");
        modules.push_str(&format!(
            "#[allow(nonstandard_style, unused, clippy::all)] #[path = {entry:?}] mod {module};\n"
        ));
    }
    #[expect(clippy::disallowed_methods, reason = "synchronous Cargo build script")]
    fs::write(out.join("modules.rs"), modules).unwrap();
}
