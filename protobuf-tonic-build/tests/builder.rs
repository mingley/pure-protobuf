//! Checks that the generated code is Prost's plus one derive per type.
#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "integration tests are sync and fail by panicking"
)]

use prost::Message as _;
use protobuf_tonic_build::{Builder, FileDescriptorSet};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const DERIVE: &str = "#[derive(::protobuf_tonic::FastMessage)]";
const CODEC: &str = "::protobuf_tonic::FastProstCodec";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn descriptors() -> FileDescriptorSet {
    FileDescriptorSet::decode(&*std::fs::read(fixture("builder.fds")).unwrap()).unwrap()
}

fn read_all(dir: &Path) -> BTreeMap<String, String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            (name, std::fs::read_to_string(path).unwrap())
        })
        .collect()
}

fn generate(run: impl FnOnce(&Path)) -> BTreeMap<String, String> {
    let dir = tempfile::tempdir().unwrap();
    run(dir.path());
    read_all(dir.path())
}

/// Removes this crate's additions. What is left must be Tonic's output.
fn strip(files: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    files
        .iter()
        .map(|(name, text)| {
            let mut kept: String = text
                .split_inclusive('\n')
                .filter(|line| line.trim() != DERIVE)
                .collect();
            kept = kept.replace(CODEC, "tonic_prost::ProstCodec");
            (name.clone(), kept)
        })
        .collect()
}

/// Ignores line breaks, which the formatter moves when the codec path changes.
fn words(files: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    files
        .iter()
        .map(|(name, text)| (name.clone(), text.split_whitespace().collect()))
        .collect()
}

fn assert_one_derive_per_type(files: &BTreeMap<String, String>) {
    for (name, text) in files {
        let mut pending = 0;
        for line in text.lines().map(str::trim) {
            if line == DERIVE {
                pending += 1;
            } else if line.starts_with("pub struct ") || line.starts_with("pub enum ") {
                // Service structs are the only types with these suffixes.
                let service = ["Client<", "Server<", "Svc<"]
                    .iter()
                    .any(|suffix| line.contains(suffix));
                assert_eq!(pending, usize::from(!service), "{name}: {line}");
                pending = 0;
            }
        }
        assert_eq!(pending, 0, "{name}: a derive without a type");
    }
}

fn check(options: impl Fn(Builder) -> Builder) -> String {
    let theirs = generate(|dir| {
        options(tonic_prost_build::configure())
            .out_dir(dir)
            .compile_fds(descriptors())
            .unwrap();
    });
    let ours = generate(|dir| {
        options(protobuf_tonic_build::configure())
            .out_dir(dir)
            .compile_fds(descriptors())
            .unwrap();
    });
    assert_eq!(words(&strip(&ours)), words(&theirs));
    assert_one_derive_per_type(&ours);
    ours["builder.v1.rs"].clone()
}

#[test]
fn messages_oneofs_and_enums_get_one_derive_each() {
    let text = check(|b| b);
    // Request, Inner, Row, Reply, two oneofs and two enumerations.
    assert_eq!(text.matches(DERIVE).count(), 8);
    // Four methods, each in the client and the server.
    assert_eq!(text.matches(CODEC).count(), 8);
}

#[test]
fn later_attributes_keep_their_order_and_paths() {
    let text = check(|b| {
        b.type_attribute(".", "#[derive(One)]")
            .message_attribute("builder.v1.Request", "#[derive(Two)]")
            .enum_attribute("kind", "#[derive(Three)]")
            .field_attribute("name", "#[four]")
    });
    assert_eq!(text.matches("#[derive(One)]").count(), 8);
    assert!(text.contains("#[four]"));
    let request = text.find("pub struct Request {").unwrap();
    let head = &text[..request];
    let ours = head.rfind(DERIVE).unwrap();
    assert!(head.rfind("#[derive(One)]").unwrap() < ours);
    assert!(ours < head.rfind("#[derive(Two)]").unwrap());
}

#[test]
fn field_type_options_pass_through() {
    let text = check(|b| {
        b.bytes(".")
            .btree_map(".")
            .boxed(".builder.v1.Request.inner")
            .boxed(".builder.v1.Request.kind.nested")
            .skip_debug(["builder.v1.Reply"])
    });
    assert!(text.contains("::prost::bytes::Bytes"));
    assert!(text.contains("BTreeMap<"));
    assert!(text.contains("Option<::prost::alloc::boxed::Box<request::Inner>>"));
}

#[test]
fn well_known_and_external_types_pass_through() {
    let external = check(|b| b.extern_path(".vendor.v1", "::vendor::v1"));
    assert!(external.contains("::vendor::v1::Stamp"));
    assert!(external.contains("::prost_types::Timestamp"));

    let ours = generate(|dir| {
        protobuf_tonic_build::configure()
            .compile_well_known_types(true)
            .extern_path(".google.protobuf.Empty", "()")
            .out_dir(dir)
            .compile_fds(descriptors())
            .unwrap();
    });
    assert_one_derive_per_type(&ours);
    assert!(ours["google.protobuf.rs"].contains("pub struct Timestamp {"));
    assert!(!ours["builder.v1.rs"].contains("prost_types"));
}

#[test]
fn a_later_codec_path_wins() {
    let text = check(|b| b.codec_path("crate::MyCodec"));
    assert!(text.contains("crate::MyCodec::default()"));
    assert!(!text.contains(CODEC));
}

#[test]
fn service_options_pass_through() {
    let client_only = check(|b| b.build_server(false).client_attribute(".", "#[mine]"));
    assert!(client_only.contains("#[mine]"));
    assert!(!client_only.contains("ThingsServer"));
    let messages_only = check(|b| b.build_server(false).build_client(false));
    assert!(!messages_only.contains(CODEC));
    check(|b| b.use_arc_self(true).generate_default_stubs(true));
}

// `file_descriptor_set_path` is also the input when protoc is skipped, so this
// reaches the `compile_protos` path without needing protoc.
#[test]
fn compile_protos_reads_a_descriptor_set() {
    let ours = generate(|dir| {
        protobuf_tonic_build::configure()
            .file_descriptor_set_path(fixture("builder.fds"))
            .skip_protoc_run()
            .include_file("all.rs")
            .out_dir(dir)
            .compile_protos(&["builder.proto"], &["."])
            .unwrap();
    });
    assert_one_derive_per_type(&ours);
    assert!(ours["all.rs"].contains("builder.v1.rs"));
}

#[test]
fn compile_with_config_accepts_a_plain_config() {
    let ours = generate(|dir| {
        let mut config = protobuf_tonic_build::Config::new();
        config.bytes(["."]);
        protobuf_tonic_build::configure()
            .out_dir(dir)
            .compile_fds_with_config(descriptors(), config)
            .unwrap();
    });
    assert_one_derive_per_type(&ours);
    assert!(ours["builder.v1.rs"].contains("bytes = \"bytes\""));
}

#[test]
fn accelerate_presets_prost_build() {
    let plain = generate(|dir| {
        prost_build::Config::new()
            .out_dir(dir)
            .compile_fds(descriptors())
            .unwrap();
    });
    let ours = generate(|dir| {
        let mut config = prost_build::Config::new();
        protobuf_tonic_build::accelerate(&mut config)
            .out_dir(dir)
            .compile_fds(descriptors())
            .unwrap();
    });
    assert_eq!(strip(&ours), plain);
    assert_one_derive_per_type(&ours);
}
