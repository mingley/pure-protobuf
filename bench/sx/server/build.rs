use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=SX_GRPC_DIR");
    println!("cargo:rerun-if-env-changed=PROTOC");
    let dir =
        PathBuf::from(env::var_os("SX_GRPC_DIR").expect("set SX_GRPC_DIR to SX's bench/grpc"));
    let include = dir.join("proto");
    let proto = include.join("bench.proto");
    println!("cargo:rerun-if-changed={}", proto.display());
    pbrs::codegen::Config::new()
        .build_client(false)
        .owned_message_fields(true)
        .compile_protos(&[proto], &[include])
        .unwrap();
}
