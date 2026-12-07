fn main() {
    let schema = "../source/proto/codec_cases.proto";
    prost_build::Config::new()
        .compile_protos(&[schema], &["../source/proto"])
        .unwrap();
    println!("cargo:rerun-if-changed={schema}");
}
