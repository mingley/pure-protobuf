fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    println!("cargo:rustc-link-search=native={}/gen", root.display());
    println!("cargo:rustc-link-lib=dylib=cpppeer");
    println!(
        "cargo:rustc-link-arg=-Wl,-rpath-link,{}/sysroot/lib",
        root.display()
    );
    println!("cargo:rerun-if-changed=../gen/libcpppeer.so");
}
