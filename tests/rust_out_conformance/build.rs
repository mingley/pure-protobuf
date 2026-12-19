#[cfg(not(feature = "registered-extensions"))]
#[expect(clippy::disallowed_methods, reason = "synchronous Cargo build script")]
#[path = "../../src/codegen/rust_out.rs"]
mod rust_out;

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
    // Keep imported files before their first user, as in --include_imports.
    ("wkt_any", "google/protobuf/any.proto"),
    ("wkt_duration", "google/protobuf/duration.proto"),
    ("wkt_empty", "google/protobuf/empty.proto"),
    ("wkt_field_mask", "google/protobuf/field_mask.proto"),
    ("wkt_struct", "google/protobuf/struct.proto"),
    ("wkt_timestamp", "google/protobuf/timestamp.proto"),
    ("wkt_wrappers", "google/protobuf/wrappers.proto"),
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
    #[cfg(feature = "registered-extensions")]
    let mut schemas = Vec::new();
    #[cfg(feature = "embedded-extensions")]
    let mut descriptors = String::new();
    for &(module, file) in SCHEMAS {
        let src = upstream.join("src");
        let input = if src.join(file).is_file() {
            src.join(file)
        } else {
            upstream.join(file)
        };
        println!("cargo:rerun-if-changed={}", input.display());
        let dest = out.join("bindings").join(module);
        fs::create_dir_all(&dest).unwrap();
        let mut command = Command::new(&protoc);
        #[cfg(feature = "registered-extensions")]
        command
            .arg("--descriptor_set_out")
            .arg(dest.join("schema.fds"));
        let status = command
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
        // Each FileDescriptorSet contributes one repeated file field. Every
        // import has its own module, so including imports here would duplicate
        // them. Concatenation preserves the exact descriptors of the bindings.
        #[cfg(feature = "registered-extensions")]
        #[expect(clippy::disallowed_methods, reason = "synchronous Cargo build script")]
        schemas.extend(fs::read(dest.join("schema.fds")).unwrap());
        #[cfg(not(feature = "registered-extensions"))]
        rust_out::prepare_rust_out(&dest).expect("prepare Rust proxies");
        let entry = dest.join(file).with_file_name("generated.rs");
        modules.push_str(&format!(
            "#[allow(nonstandard_style, unused, clippy::all)] #[path = {entry:?}] mod {module};\n"
        ));
        #[cfg(feature = "embedded-extensions")]
        {
            // protoc's rust/naming.cc DescriptorInfoName.
            let symbol = file
                .trim_end_matches(".proto")
                .replace(['/', '-'], "_")
                .to_ascii_uppercase();
            descriptors.push_str(&format!(
                "&{module}::__unstable::{symbol}_DESCRIPTOR_INFO,\n"
            ));
        }
    }
    #[cfg(feature = "embedded-extensions")]
    modules.push_str(&format!(
        "static SCHEMA_FILES: &[&protobuf::runtime::__unstable::DescriptorInfo] = &[{descriptors}];\n"
    ));
    #[cfg(any(feature = "registered-extensions", feature = "embedded-extensions"))]
    add_policy_fixture(&mut modules, &out, Path::new(&protoc));
    #[cfg(feature = "registered-extensions")]
    {
        let pool = protobuf::DescriptorPool::from_file_descriptor_set(&schemas).unwrap();
        for &(_, file) in SCHEMAS {
            assert!(
                pool.get_file(file).is_some(),
                "missing descriptor for {file}"
            );
        }
        protobuf::codegen::prepare_rust_out_with_extensions(out.join("bindings"), &pool).unwrap();
        #[expect(clippy::disallowed_methods, reason = "synchronous Cargo build script")]
        fs::write(out.join("schemas.fds"), &schemas).unwrap();
        #[cfg(feature = "formats")]
        add_format_handlers(&mut modules, &pool);
    }
    #[expect(clippy::disallowed_methods, reason = "synchronous Cargo build script")]
    fs::write(out.join("modules.rs"), modules).unwrap();
}

// Public rust_out emits no full-name trait. Provide it alongside each
// top-level generated message, using the same canonical name for dispatch.
#[cfg(feature = "formats")]
fn add_format_handlers(modules: &mut String, pool: &protobuf::DescriptorPool) {
    use std::fmt::Write as _;

    let mut handlers = String::new();
    for name in pool.collect_names() {
        let host = pool.get_message(&name).unwrap();
        let file = pool.get_file(&host.file_name).unwrap();
        if name.rsplit_once('.').map_or("", |(scope, _)| scope) != file.package {
            continue;
        }
        let (module, _) = SCHEMAS
            .iter()
            .find(|(_, input)| *input == host.file_name)
            .expect("message must have a generated module");
        let ty = format!("crate::{module}::{}", host.name);
        writeln!(
            modules,
            "impl protobuf::MessageName for {ty} {{ const FULL_NAME: &'static str = {name:?}; }}"
        )
        .unwrap();
        writeln!(handlers, "({name:?}, formats::roundtrip::<{ty}>),").unwrap();
    }
    writeln!(
        modules,
        "static FORMAT_HANDLERS: &[(&str, formats::Handler)] = &[{handlers}];"
    )
    .unwrap();
}

#[cfg(any(feature = "registered-extensions", feature = "embedded-extensions"))]
fn add_policy_fixture(modules: &mut String, out: &Path, protoc: &Path) {
    println!("cargo:rerun-if-changed=proto/extension_policy.proto");
    println!("cargo:rerun-if-changed=proto/imported_extension.proto");
    let dir = out.join("extension_policy");
    fs::create_dir_all(&dir).unwrap();
    let mut command = Command::new(protoc);
    #[cfg(feature = "registered-extensions")]
    let file = out.join("extension_policy.fds");
    #[cfg(feature = "registered-extensions")]
    command.arg("--descriptor_set_out").arg(&file);
    let status = command
        .arg("-Iproto")
        .arg(format!("--rust_out={}", dir.display()))
        .arg("--rust_opt=experimental-codegen=enabled,kernel=upb")
        .arg("extension_policy.proto")
        .arg("imported_extension.proto")
        .status()
        .unwrap();
    assert!(status.success());
    #[cfg(not(feature = "registered-extensions"))]
    rust_out::prepare_rust_out(&dir).unwrap();
    #[cfg(feature = "registered-extensions")]
    #[expect(clippy::disallowed_methods, reason = "synchronous Cargo build script")]
    let pool =
        protobuf::DescriptorPool::from_file_descriptor_set(&fs::read(file).unwrap()).unwrap();
    #[cfg(feature = "registered-extensions")]
    protobuf::codegen::prepare_rust_out_with_extensions(&dir, &pool).unwrap();
    let entry = dir.join("generated.rs");
    modules.push_str(&format!(
        "#[cfg(test)] #[allow(clippy::wrong_self_convention)] #[path = {entry:?}] mod extension_policy;\n"
    ));
}
