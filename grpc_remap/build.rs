#[path = "../src/codegen/rust_out.rs"]
mod rust_out;

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../proto/person.proto");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let proto_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../proto");
    let proto = proto_dir.join("person.proto");
    let status = Command::new("protoc")
        .arg(format!("--rust_out={}", out.display()))
        .arg("--rust_opt=experimental-codegen=enabled,kernel=upb")
        .arg("-I")
        .arg(&proto_dir)
        .arg(&proto)
        .status()
        .expect("run protoc --rust_out person.proto");
    if !status.success() {
        panic!("protoc --rust_out person.proto failed: {status}");
    }
    println!("cargo:rerun-if-changed=generated");
    for name in ["helloworld.u.pb.rs", "helloworld.rs"] {
        std::fs::copy(PathBuf::from("generated").join(name), out.join(name)).expect("copy service");
    }
    rust_out::prepare_rust_out(&out).expect("prepare Rust proxies");
    let r#gen = out.join("generated.rs");
    let pb = out.join("person.u.pb.rs");
    let src = std::fs::read_to_string(&r#gen).expect("read generated.rs");
    let src = src.replace(
        "#[path=\"person.u.pb.rs\"]",
        &format!("#[path=\"{}\"]", pb.display()),
    );
    std::fs::write(&r#gen, src).expect("rewrite generated.rs path");
}
