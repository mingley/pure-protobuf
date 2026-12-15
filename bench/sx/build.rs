use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=SX_GRPC_DIR");
    println!("cargo:rerun-if-env-changed=PROTOC");
    let dir =
        PathBuf::from(env::var_os("SX_GRPC_DIR").expect("set SX_GRPC_DIR to SX's bench/grpc"));
    let include = dir.join("proto");
    let proto = include.join("bench.proto");
    println!("cargo:rerun-if-changed={}", proto.display());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for name in ["pbrs", "prost"] {
        fs::create_dir_all(out.join(name)).unwrap();
    }
    pbrs::codegen::Config::new()
        .build_client(false)
        .build_server(false)
        .owned_message_fields(true)
        .no_reflect(true)
        .emit_json(false)
        .emit_text(false)
        .out_dir(out.join("pbrs"))
        .compile_protos(&[&proto], &[&include])
        .unwrap();
    prost_build::Config::new()
        .out_dir(out.join("prost"))
        .compile_protos(&[&proto], &[&include])
        .unwrap();
}
