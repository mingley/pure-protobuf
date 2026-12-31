//! Generates each schema twice with protobuf-tonic-build, using different
//! field options, and `foreign.v1` with plain tonic-prost-build.

use std::path::PathBuf;

const PROTOS: &[&str] = &[
    "swap.proto",
    "legacy.proto",
    "records.proto",
    "codec_cases.proto",
];
const INCLUDES: &[&str] = &["proto", "../../proto"];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = PathBuf::from(std::env::var("OUT_DIR")?);
    for dir in ["foreign", "hashed", "ordered", "options"] {
        std::fs::create_dir_all(out.join(dir))?;
    }

    tonic_prost_build::configure()
        .out_dir(out.join("foreign"))
        .compile_protos(&["foreign.proto"], INCLUDES)?;

    // Prost's defaults, with `Bytes` in one message only.
    protobuf_tonic_build::configure()
        .out_dir(out.join("hashed"))
        .file_descriptor_set_path(out.join("schema.fds"))
        .extern_path(".foreign.v1", "crate::foreign")
        .boxed(".swap.v1.Boxed.inner")
        .boxed(".swap.v1.Boxed.pick.picked")
        .bytes(".swap.v1.Choice")
        .compile_protos(PROTOS, INCLUDES)?;

    protobuf_tonic_build::configure()
        .out_dir(out.join("ordered"))
        .extern_path(".foreign.v1", "crate::foreign")
        .boxed(".swap.v1.Boxed.inner")
        .boxed(".swap.v1.Boxed.pick.picked")
        .btree_map(".")
        .bytes(".")
        .compile_protos(PROTOS, INCLUDES)?;

    // Options that change what else is generated. This only has to compile.
    protobuf_tonic_build::configure()
        .out_dir(out.join("options"))
        .include_file("all.rs")
        .compile_well_known_types(true)
        .skip_debug(["."])
        .type_attribute(".", "#[allow(clippy::large_enum_variant)]")
        .field_attribute(".", "#[allow(dead_code)]")
        .compile_protos(PROTOS, INCLUDES)?;
    Ok(())
}
