fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR")?);
    protobuf_tonic_build::configure()
        .file_descriptor_set_path(out.join("app.bin"))
        .bytes(".app.v1.Order.signature")
        .type_attribute("app.v1.Item", "#[derive(PartialOrd)]")
        .compile_protos(&["../proto/app.proto"], &["../proto"])?;
    Ok(())
}
