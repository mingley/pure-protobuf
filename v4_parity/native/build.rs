#![allow(clippy::all)]
include!("../libs.rs");
#[path = "../suites.rs"]
mod suites;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let includes = ["vendor/google", "vendor/google/rust-tests/shared", "v4_parity/proto"].map(|d| root.join(d));
    let files: Vec<&str> = LIBS.iter().flat_map(|l| l.2.iter().copied()).chain(["parity_trait_names.proto", "parity_outside.proto"]).collect();
    protobuf::codegen::Config::new()
        .runtime_crate("protobuf")
        .stubs(protobuf::codegen::Stubs::None)
        .compile_protos(&files, &includes)
        .unwrap();
    // `tests/extension_records.rs` extends messages of this crate.
    let records = out.join("records");
    std::fs::create_dir_all(&records).unwrap();
    let extensions = ["parity_extensions.proto", "rust/test/extensions.proto", "rust/test/extensions_separate_file.proto"];
    protobuf::codegen::Config::new()
        .runtime_crate("protobuf")
        .stubs(protobuf::codegen::Stubs::None)
        .out_dir(&records)
        .extern_path(".parity.ext.Host", "::v4_parity::parity::outside::Host")
        .extern_path(".third_party_protobuf_rust_test.TestExtensions", "::v4_parity::parity::outside::TestExtensions")
        .compile_protos(&extensions, &includes)
        .unwrap();
    let mut mods = String::from("include!(concat!(env!(\"OUT_DIR\"), \"/mod.rs\"));\n");
    for (name, packages, _) in LIBS {
        let uses: String = packages
            .split('+')
            .map(|p| format!("pub use crate::{p}{}*; ", if p.is_empty() { "" } else { "::" }))
            .collect();
        mods.push_str(&format!("pub mod {name}_rust_proto {{ {uses}}}\n"));
    }
    std::fs::write(out.join("protos.rs"), mods).unwrap();
    suites::emit(&root, &out, &["v4_parity/cases", "v4_parity/native_cases"]);
}
