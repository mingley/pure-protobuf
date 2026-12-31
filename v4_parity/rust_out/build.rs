#![allow(clippy::all)]
include!("../libs.rs");
include!("../protoc.rs");
#[path = "../suites.rs"]
mod suites;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    protoc(&root, &out, |dir| protobuf::codegen::prepare_rust_out(dir).unwrap());
    suites::emit(&root, &out, &["v4_parity/cases"]);
}
