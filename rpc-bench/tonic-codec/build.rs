//! Generate pbrs and Prost messages from one schema.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "build script")]

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=proto/shapes.proto");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    for name in ["pbrs", "prost"] {
        fs::create_dir_all(out.join(name)).unwrap();
    }
    pbrs::codegen::Config::new()
        .out_dir(out.join("pbrs"))
        .compile_protos(&["proto/shapes.proto"], &["proto"])
        .expect("pbrs codegen");
    tonic_prost_build::configure()
        .out_dir(out.join("prost"))
        // Adds trait impls beside Prost's and leaves the structs as they are.
        .type_attribute(".", "#[derive(::protobuf_tonic::FastMessage)]")
        .compile_protos(&["proto/shapes.proto"], &["proto"])
        .expect("prost codegen");
}
