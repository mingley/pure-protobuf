use std::{env, fs, path::PathBuf};
fn main() {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shared = here.join("../../../proto");
    let protos = [shared.join("codec_cases.proto"), here.join("packed.proto"), here.join("records.proto")];
    let includes = [shared, here];
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for name in ["pbrs", "prost"] {
        fs::create_dir_all(out.join(name)).unwrap();
    }
    pbrs::codegen::Config::new()
        .owned_message_fields(env::var_os("CARGO_FEATURE_OWNED_MESSAGES").is_some())
        .out_dir(out.join("pbrs"))
        .compile_protos(&protos, &includes)
        .unwrap();
    prost_build::Config::new()
        .out_dir(out.join("prost"))
        .compile_protos(&protos, &includes)
        .unwrap();
}
