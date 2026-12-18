#[path = "../src/codegen/rust_out.rs"]
mod rust_out;

fn main() -> std::io::Result<()> {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for source in [
        "src/person.u.pb.rs",
        "../tonic-bench/checked_v4/codec_cases.u.pb.rs",
    ] {
        println!("cargo:rerun-if-changed={source}");
        let name = std::path::Path::new(source).file_name().unwrap();
        std::fs::copy(source, out.join(name))?;
    }
    let source = "../bench/src/peer_gen/gpb36_tat";
    println!("cargo:rerun-if-changed={source}");
    let dest = out.join("all_types");
    std::fs::create_dir_all(&dest)?;
    for file in std::fs::read_dir(source)? {
        let file = file?;
        if file.file_type()?.is_file() && file.path().extension().is_some_and(|ext| ext == "rs") {
            std::fs::copy(file.path(), dest.join(file.file_name()))?;
        }
    }
    rust_out::prepare_rust_out(out)
}
