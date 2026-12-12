fn main() {
    let proto = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    pbrs::codegen::Config::new()
        .owned_message_fields(false)
        .out_dir("proof")
        .compile_protos(&[proto.join("codec_cases.proto")], &[proto])
        .unwrap();
}
