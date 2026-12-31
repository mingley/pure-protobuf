use std::fs;
use std::path::{Path, PathBuf};

/// `no_internal_access_test` only holds in Bazel builds. The other two are empty.
const SKIP: &[&str] = &["no_internal_access_test", "package_disambiguation_test", "extensions_test"];

/// Copy each suite next to a registry that declares it as a module.
/// The only edits point `protos` at the test crate's root.
/// `local` lists the directories of cases to add to Google's suites.
pub fn emit(root: &Path, out: &Path, local: &[&str]) {
    let mut files: Vec<PathBuf> = Vec::new();
    let shared = ["vendor/google/rust-tests/shared", "vendor/google/rust-tests/shared/utf8"];
    for dir in shared.iter().chain(local) {
        let dir = root.join(dir);
        println!("cargo:rerun-if-changed={}", dir.display());
        files.extend(fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()));
    }
    files.retain(|p| p.extension().is_some_and(|e| e == "rs"));
    files.sort();
    let dest = out.join("suites");
    fs::create_dir_all(&dest).unwrap();
    let mut registry = String::new();
    for path in files {
        let name = path.file_stem().unwrap().to_str().unwrap();
        if SKIP.contains(&name) {
            continue;
        }
        let text = fs::read_to_string(&path)
            .unwrap()
            .replace("#[cfg(not(bzl))]\nmod protos;\n", "")
            .replace("#[cfg(not(bzl))]\nuse protos::*;\n", "");
        let body = text.find("\nuse ").map_or(0, |i| i + 1);
        let target = dest.join(format!("{name}.rs"));
        fs::write(&target, format!("{}#[allow(unused_imports)]\nuse crate::protos::*;\n{}", &text[..body], &text[body..])).unwrap();
        registry.push_str(&format!("#[path = {target:?}]\nmod {name};\n"));
    }
    fs::write(out.join("suites.rs"), registry).unwrap();
}
