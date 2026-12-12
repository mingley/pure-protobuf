use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for kind in ["plain", "typed"] {
        fs::create_dir_all(out.join(kind)).unwrap();
        let mut cfg = pbrs::codegen::Config::new();
        if kind == "typed" {
            cfg.typed_extension("tags.extra");
        }
        cfg.out_dir(out.join(kind))
            .compile_protos(&["tags.proto"], &["."])
            .unwrap();
    }
    assert!(
        Command::new("protoc")
            .args(["-I.", "tags.proto", "-o"])
            .arg(out.join("tags.bin"))
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rerun-if-changed=tags.proto");
}
