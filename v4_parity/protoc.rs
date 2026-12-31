use std::path::Path;
use std::process::Command;

/// Generate bindings for [`LIBS`] with `protoc --rust_out` and list them as
/// modules in `protos.rs`. `adapt` can edit each directory that protoc wrote.
fn protoc(root: &Path, out: &Path, adapt: impl Fn(&Path)) {
    println!(
        "cargo:rerun-if-changed={}",
        root.join("vendor/google/rust/test").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        root.join("v4_parity/proto").display()
    );
    println!("cargo:rerun-if-env-changed=PROTOC");
    let mapping: String = LIBS
        .iter()
        .map(|(name, _, files)| {
            format!(
                "crate::{name}_rust_proto\n{}\n{}\n",
                files.len(),
                files.join("\n")
            )
        })
        .collect();
    let mapping_path = out.join("crate_mapping.txt");
    std::fs::write(&mapping_path, mapping).unwrap();
    let protoc = std::env::var("PROTOC").unwrap_or_else(|_| "protoc".into());
    let mut mods = String::new();
    for (name, _, files) in LIBS {
        let dest = out.join("gen").join(name);
        std::fs::create_dir_all(&dest).unwrap();
        let status = Command::new(&protoc)
            .args(*files)
            .arg(format!("--rust_out={}", dest.display()))
            .arg(format!(
                "--rust_opt=experimental-codegen=enabled,kernel=upb,crate_mapping={}",
                mapping_path.display()
            ))
            .args(
                [
                    "vendor/google",
                    "vendor/google/rust-tests/shared",
                    "v4_parity/proto",
                ]
                .map(|d| format!("-I{}", root.join(d).display())),
            )
            .status()
            .unwrap();
        assert!(status.success(), "protoc --rust_out failed for {name}");
        adapt(&dest);
        let entry = dest.join(files[0]).parent().unwrap().join("generated.rs");
        mods.push_str(&format!(
            "#[path = {entry:?}]\npub mod {name}_rust_proto;\n"
        ));
    }
    std::fs::write(out.join("protos.rs"), mods).unwrap();
}
