//! Isolated consumers of `cargo package` tarballs, not the git tree.
//!
//! Unpacks each `.crate` outside the workspace and `cargo run`s a tiny bin
//! against the path. Adapters' packaged manifests depend on crates.io `pbrs`;
//! `[patch.crates-io]` points that at the unpacked core so this test does not
//! need the version to be live.
//!
//! Set `PBRS_PACKAGE_ARCHIVE_DIR` to exercise five existing, version-matched
//! archives with `unpacked_crates_build_isolated_consumers`. This skips
//! repacking and tests consumer behavior. Verify archive digests and provenance
//! separately. The independent source-inventory test still inventories the workspace.
//!
//! Adapter packing rewrites the path `pbrs` dep to crates.io. Try cargo
//! without `--offline` first (GitHub Actions can download it); fall back to
//! `--offline` when `crates-io` is `replace-with` artifactory and the cache
//! already has `pbrs`.

#![allow(
    clippy::disallowed_methods,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unimplemented,
    unreachable_pub,
    reason = "integration tests are sync; they spawn cargo and write fixtures"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn apply_cargo_home(cmd: &mut Command) {
    if let Some(h) = std::env::var_os("CARGO_HOME") {
        cmd.env("CARGO_HOME", h);
    }
}

fn dump(out: &Output) -> String {
    format!(
        "status={}\nstdout:\n{}\nstderr:\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Try without `--offline` first (CI can reach crates.io). If that fails,
/// retry with `--offline` (local `crates-io` may be `replace-with` artifactory
/// while the crates.io cache already has `pbrs`).
fn cargo_online_then_offline(mut build: impl FnMut(bool) -> Command, what: &str) -> Output {
    let mut online = build(false);
    apply_cargo_home(&mut online);
    let online_out = online.output().unwrap_or_else(|e| panic!("{what}: {e}"));
    if online_out.status.success() {
        return online_out;
    }
    let online_dump = dump(&online_out);
    println!("{what}: without --offline failed; retrying --offline");
    let mut offline = build(true);
    apply_cargo_home(&mut offline);
    let offline_out = offline
        .output()
        .unwrap_or_else(|e| panic!("{what} --offline: {e}"));
    assert!(
        offline_out.status.success(),
        "{what} failed without --offline, then with --offline:\n--- without --offline ---\n{online_dump}\n--- --offline ---\n{}",
        dump(&offline_out)
    );
    offline_out
}

/// First `[package]` `name` / `version` in a manifest. Not a TOML parser.
fn package_ident(manifest: &Path) -> (String, String) {
    let text = std::fs::read_to_string(manifest).unwrap();
    let mut in_package = false;
    let mut name = None;
    let mut version = None;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_package = t == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        if let Some(rest) = t.strip_prefix("name = \"") {
            name = Some(rest.trim_end_matches('"').to_string());
        }
        if let Some(rest) = t.strip_prefix("version = \"") {
            version = Some(rest.trim_end_matches('"').to_string());
        }
    }
    (
        name.expect("package name"),
        version.expect("package version"),
    )
}

fn outside_dir(kind: &str, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pbrs-{kind}-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        name
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn cargo_package_cmd(pkg: &str, target_dir: &Path, list: bool, offline: bool) -> Command {
    let mut cmd = Command::new("cargo");
    cmd.args(["package", "-p", pkg]);
    if list {
        cmd.arg("--list");
    }
    cmd.args(["--no-verify", "--allow-dirty"]);
    if offline {
        cmd.arg("--offline");
    }
    cmd.current_dir(repo_root())
        .env("CARGO_TARGET_DIR", target_dir)
        .env("CARGO_TERM_COLOR", "never");
    cmd
}

fn cargo_package_list(pkg: &str, target_dir: &Path) -> Vec<String> {
    let out = cargo_online_then_offline(
        |offline| cargo_package_cmd(pkg, target_dir, true, offline),
        &format!("cargo package --list -p {pkg}"),
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_string)
        .collect()
}

/// Pack all crates in one invocation. Cargo then resolves each adapter's
/// `pbrs` requirement against the core it just packed (a local registry
/// overlay), so adapters pack before a new core version is on crates.io
/// and the workspace `Cargo.lock` is not rewritten. A core change that
/// adapters depend on still needs a new core version: an already-published
/// version wins over the local copy.
fn cargo_package_all(pkgs: &[&str], target_dir: &Path) {
    cargo_online_then_offline(
        |offline| {
            let mut cmd = Command::new("cargo");
            cmd.arg("package");
            for pkg in pkgs {
                cmd.args(["-p", pkg]);
            }
            cmd.args(["--no-verify", "--allow-dirty", "--registry", "crates-io"]);
            if offline {
                cmd.arg("--offline");
            }
            cmd.current_dir(repo_root())
                .env("CARGO_TARGET_DIR", target_dir)
                .env("CARGO_TERM_COLOR", "never");
            cmd
        },
        &format!("cargo package -p {}", pkgs.join(" -p ")),
    );
}

fn unpack_crate(crate_file: &Path, dest: &Path) -> PathBuf {
    std::fs::create_dir_all(dest).unwrap();
    let out = Command::new("tar")
        .args(["-xzf"])
        .arg(crate_file)
        .current_dir(dest)
        .output()
        .expect("tar");
    assert!(
        out.status.success(),
        "tar -xzf {} failed:\n{}",
        crate_file.display(),
        dump(&out)
    );
    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(dest).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            dirs.push(entry.path());
        }
    }
    assert_eq!(
        dirs.len(),
        1,
        "expected one top-level directory in {}",
        dest.display()
    );
    dirs.pop().unwrap()
}

fn write_consumer(dir: &Path, toml: &str, main_rs: &str) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), toml).unwrap();
    std::fs::write(dir.join("src/main.rs"), main_rs).unwrap();
}

fn cargo_run_consumer(dir: &Path, expected_stdout: &str) {
    let target = repo_root().join("target/integration-consumers");
    let out = cargo_online_then_offline(
        |offline| {
            let mut cmd = Command::new("cargo");
            cmd.args(["run", "--quiet"]);
            if offline {
                cmd.arg("--offline");
            }
            cmd.current_dir(dir)
                .env("CARGO_TARGET_DIR", &target)
                .env("CARGO_TERM_COLOR", "never");
            cmd
        },
        &format!("isolated consumer in {}", dir.display()),
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        expected_stdout,
        "consumer stdout:\n{}",
        dump(&out)
    );
    println!("{expected_stdout}");
}

fn assert_licenses(pkg: &str, list: &[String]) {
    for want in ["LICENSE-MIT", "LICENSE-APACHE"] {
        assert!(
            list.iter()
                .any(|line| { Path::new(line).file_name().is_some_and(|n| n == want) }),
            "{pkg} package list missing {want}:\n{}",
            list.join("\n")
        );
    }
}

#[test]
fn core_package_contains_only_shipped_files() {
    let target = repo_root().join("target/package-consumer-inventory");
    let list = cargo_package_list("pbrs", &target);
    assert!(list.iter().any(|name| name == "README.md"));
    assert!(
        list.iter()
            .any(|name| name == "vendor/google/conformance_fds.bin")
    );
    let unrelated: Vec<_> = list
        .iter()
        .filter(|name| {
            name.starts_with("third_party/")
                || name.starts_with("docs/")
                || name.starts_with("tests/")
                || name.as_str() == "vendor/google/README.md"
        })
        .collect();
    assert!(
        unrelated.is_empty(),
        "core crate includes {} unrelated files (first five: {:?})",
        unrelated.len(),
        unrelated.iter().take(5).collect::<Vec<_>>()
    );
}

#[test]
fn unpacked_crates_build_isolated_consumers() {
    let (pbrs_name, pbrs_ver) = package_ident(&repo_root().join("Cargo.toml"));
    let (grpc_name, grpc_ver) = package_ident(&repo_root().join("pbrs-grpc/Cargo.toml"));
    let (tonic_name, tonic_ver) = package_ident(&repo_root().join("protobuf-tonic/Cargo.toml"));
    let (derive_name, derive_ver) =
        package_ident(&repo_root().join("protobuf-tonic-derive/Cargo.toml"));
    let (build_name, build_ver) =
        package_ident(&repo_root().join("protobuf-tonic-build/Cargo.toml"));
    assert_eq!(pbrs_name, "pbrs");
    assert_eq!(grpc_name, "pbrs-grpc");
    assert_eq!(tonic_name, "protobuf-tonic");
    assert_eq!(derive_name, "protobuf-tonic-derive");
    assert_eq!(build_name, "protobuf-tonic-build");

    let crate_dir = if let Some(input) = std::env::var_os("PBRS_PACKAGE_ARCHIVE_DIR") {
        let dir = PathBuf::from(input);
        assert!(
            dir.is_dir(),
            "PBRS_PACKAGE_ARCHIVE_DIR must be an existing directory: {}",
            dir.display()
        );
        // tar is launched from the extraction directory, so resolve a relative input here.
        dir.canonicalize().unwrap_or_else(|err| {
            panic!("cannot resolve archive directory {}: {err}", dir.display())
        })
    } else {
        let pack_target = repo_root().join("target").join("package-consumer-pack");
        let _ = std::fs::remove_dir_all(&pack_target);
        std::fs::create_dir_all(&pack_target).unwrap();

        for (pkg, ver) in [
            (pbrs_name.as_str(), pbrs_ver.as_str()),
            (grpc_name.as_str(), grpc_ver.as_str()),
            (derive_name.as_str(), derive_ver.as_str()),
            (tonic_name.as_str(), tonic_ver.as_str()),
            (build_name.as_str(), build_ver.as_str()),
        ] {
            let list = cargo_package_list(pkg, &pack_target);
            println!("--- cargo package -p {pkg} --list ({pkg}-{ver}.crate) ---");
            for line in &list {
                println!("{line}");
            }
            assert_licenses(pkg, &list);
        }
        cargo_package_all(
            &[
                &pbrs_name,
                &derive_name,
                &tonic_name,
                &grpc_name,
                &build_name,
            ],
            &pack_target,
        );

        pack_target.join("package")
    };
    let pbrs_crate = crate_dir.join(format!("{pbrs_name}-{pbrs_ver}.crate"));
    let grpc_crate = crate_dir.join(format!("{grpc_name}-{grpc_ver}.crate"));
    let tonic_crate = crate_dir.join(format!("{tonic_name}-{tonic_ver}.crate"));
    let derive_crate = crate_dir.join(format!("{derive_name}-{derive_ver}.crate"));
    let build_crate = crate_dir.join(format!("{build_name}-{build_ver}.crate"));
    for p in [
        &pbrs_crate,
        &grpc_crate,
        &tonic_crate,
        &derive_crate,
        &build_crate,
    ] {
        assert!(p.is_file(), "missing {}", p.display());
        println!("consumer archive: {}", p.display());
    }

    let unpack_root = outside_dir("unpacked", "crates");
    assert!(
        !unpack_root.starts_with(repo_root()),
        "unpack dir must be outside the workspace: {}",
        unpack_root.display()
    );
    let pbrs_src = unpack_crate(&pbrs_crate, &unpack_root.join("pbrs"));
    let grpc_src = unpack_crate(&grpc_crate, &unpack_root.join("pbrs-grpc"));
    let tonic_src = unpack_crate(&tonic_crate, &unpack_root.join("protobuf-tonic"));
    let derive_src = unpack_crate(&derive_crate, &unpack_root.join("protobuf-tonic-derive"));
    let build_src = unpack_crate(&build_crate, &unpack_root.join("protobuf-tonic-build"));

    let pbrs_consumer = outside_dir("consumer", "pbrs");
    write_consumer(
        &pbrs_consumer,
        &format!(
            "[package]\nname = \"pbrs-pkg-consumer\"\nversion = \"0.0.1\"\nedition = \"2021\"\n[workspace]\n[dependencies]\npbrs = {{ path = \"{}\" }}\n",
            pbrs_src.display()
        ),
        r#"use pbrs::Parse;
fn main() {
    let mut p = pbrs::testdata::Person::new();
    p.set_name("ada");
    p.set_id(42);
    let bytes = pbrs::Serialize::serialize(&p).expect("serialize");
    let q = pbrs::testdata::Person::parse(&bytes).expect("parse");
    assert_eq!(q.name(), "ada");
    println!("ada");
}
"#,
    );
    cargo_run_consumer(&pbrs_consumer, "ada");

    let grpc_consumer = outside_dir("consumer", "pbrs-grpc");
    write_consumer(
        &grpc_consumer,
        &format!(
            "[package]\nname = \"pbrs-grpc-pkg-consumer\"\nversion = \"0.0.1\"\nedition = \"2021\"\n[workspace]\n[dependencies]\npbrs-grpc = {{ path = \"{}\" }}\n[patch.crates-io]\npbrs = {{ path = \"{}\" }}\n",
            grpc_src.display(),
            pbrs_src.display()
        ),
        r#"fn main() {
    let s = pbrs_grpc::Status::from_code(pbrs_grpc::Code::Ok);
    assert!(s.is_ok());
    println!("{}", s.code().name());
}
"#,
    );
    cargo_run_consumer(&grpc_consumer, "OK");

    // The build crate generates Prost messages that use the packed derive.
    let tonic_consumer = outside_dir("consumer", "protobuf-tonic");
    write_consumer(
        &tonic_consumer,
        &format!(
            "[package]\nname = \"protobuf-tonic-pkg-consumer\"\nversion = \"0.0.1\"\nedition = \"2021\"\n[workspace]\n[dependencies]\nprost = \"0.14\"\nprotobuf-tonic = {{ path = \"{}\" }}\n[build-dependencies]\nprotobuf-tonic-build = {{ path = \"{}\" }}\n[patch.crates-io]\npbrs = {{ path = \"{}\" }}\nprotobuf-tonic-derive = {{ path = \"{}\" }}\n",
            tonic_src.display(),
            build_src.display(),
            pbrs_src.display(),
            derive_src.display()
        ),
        r#"mod pb {
    include!(concat!(env!("OUT_DIR"), "/note.rs"));
}
use protobuf_tonic::{FastMessage, FastProstCodec, ProtobufCodec};
fn main() {
    let _ = ProtobufCodec::<(), ()>::default();
    let _ = FastProstCodec::<pb::Note, pb::Note>::default();
    let note = pb::Note { text: "ada".to_owned() };
    let decoded = pb::Note::fast_decode(note.fast_encode_to_vec().into()).expect("decode");
    println!("{}", decoded.text);
}
"#,
    );
    std::fs::write(
        tonic_consumer.join("build.rs"),
        "fn main() -> std::io::Result<()> {\n    protobuf_tonic_build::compile_protos(\"proto/note.proto\")\n}\n",
    )
    .unwrap();
    std::fs::create_dir_all(tonic_consumer.join("proto")).unwrap();
    std::fs::write(
        tonic_consumer.join("proto/note.proto"),
        "syntax = \"proto3\";\npackage note;\nmessage Note { string text = 1; }\n",
    )
    .unwrap();
    cargo_run_consumer(&tonic_consumer, "ada");
}
