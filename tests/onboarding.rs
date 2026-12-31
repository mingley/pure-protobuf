//! Advertised quickstarts as fresh-directory consumers of the path crates.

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
    reason = "integration tests are sync; generated fixtures live in the test crate"
)]

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[allow(
    clippy::disallowed_types,
    reason = "synchronous child Cargo runs share a cache and never hold this lock across await"
)]
static CARGO_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

const HELLO_PROTO: &str = r#"syntax = "proto3";
package helloworld;

service Greeter {
  rpc SayHello (HelloRequest) returns (HelloReply);
}

message HelloRequest { string name = 1; }
message HelloReply { string message = 1; }
"#;

const NATIVE_MAIN: &str = r#"include!(concat!(env!("OUT_DIR"), "/hello.rs"));
use pbrs_grpc::{Request, Response, Status};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpListener;

struct Echo;

impl Greeter for Echo {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let name = request.get_ref().name().to_str().unwrap_or_default();
        let mut reply = HelloReply::new();
        reply.set_message(format!("hello {name}"));
        Ok(Response::new(reply))
    }
}

#[tokio::main]
async fn main() -> Result<(), Status> {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        GreeterServer::new(Echo).serve_listener(listener).await.ok();
    });
    let mut last = Status::unavailable("connect");
    let mut client = None;
    for _ in 0..80 {
        match GreeterClient::connect(addr).await {
            Ok(c) => {
                client = Some(c);
                break;
            }
            Err(e) => {
                last = e;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    let client = client.ok_or(last)?;
    let mut req = HelloRequest::new();
    req.set_name("ada");
    let reply = client.say_hello(Request::new(req)).await?;
    println!("{}", reply.get_ref().message().to_str().unwrap_or_default());
    Ok(())
}
"#;

const TONIC_MAIN: &str = r#"include!(concat!(env!("OUT_DIR"), "/hello.rs"));
use std::time::Duration;
use tokio::net::TcpListener;
use tonic::transport::{Channel, Server};
use tonic::{Request, Response, Status};

struct Echo;

impl Greeter for Echo {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let name = request.get_ref().name().to_str().unwrap_or_default();
        let mut reply = HelloReply::new();
        reply.set_message(format!("hello {name}"));
        Ok(Response::new(reply))
    }
}

#[tokio::main]
async fn main() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        Server::builder()
            .add_service(GreeterServer::new(Echo))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener))
            .await
            .ok();
    });
    let mut last = String::from("connect");
    let mut client = None;
    for _ in 0..80 {
        match Channel::from_shared(format!("http://{addr}"))
            .expect("uri")
            .connect()
            .await
        {
            Ok(ch) => {
                client = Some(GreeterClient::new(ch));
                break;
            }
            Err(e) => {
                last = e.to_string();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    let mut client = client.unwrap_or_else(|| panic!("connect: {last}"));
    let mut req = HelloRequest::new();
    req.set_name("ada");
    let resp = client.say_hello(Request::new(req)).await.expect("unary");
    println!("{}", resp.into_inner().message().to_str().unwrap_or_default());
}
"#;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = repo_root().join("target").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    dir
}

fn scratch_unique(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let root = repo_root().join("target");
    std::fs::create_dir_all(&root).expect("scratch root");
    loop {
        let dir = root.join(format!(
            "{name}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => panic!("create scratch directory {}: {e}", dir.display()),
        }
    }
}

#[test]
fn scratch_unique_does_not_reuse_a_cached_directory() {
    let first = scratch_unique("pbrs-onboarding-unique");
    std::fs::write(first.join("marker"), b"old cache").expect("marker");
    let second = scratch_unique("pbrs-onboarding-unique");
    assert_ne!(first, second);
    assert!(!second.join("marker").exists());
}

#[derive(Clone, Copy)]
struct DescriptorFixture {
    dir: &'static str,
    proto: &'static str,
    fds: &'static str,
    tonic: bool,
    emit_deps: bool,
}

const DESCRIPTOR_FIXTURES: &[DescriptorFixture] = &[
    DescriptorFixture {
        dir: "pbrs-grpc/proto",
        proto: "hello.proto",
        fds: "hello.fds",
        tonic: false,
        emit_deps: false,
    },
    DescriptorFixture {
        dir: "pbrs-grpc/proto",
        proto: "grpc/testing/test.proto",
        fds: "grpc_testing_test.fds",
        tonic: false,
        emit_deps: true,
    },
    DescriptorFixture {
        dir: "pbrs-grpc/tests/proto",
        proto: "kv.proto",
        fds: "kv.fds",
        tonic: false,
        emit_deps: false,
    },
    DescriptorFixture {
        dir: "pbrs-grpc/tests/proto",
        proto: "extend.proto",
        fds: "extend.fds",
        tonic: false,
        emit_deps: false,
    },
    DescriptorFixture {
        dir: "pbrs-grpc/proto",
        proto: "grpc/health/v1/health.proto",
        fds: "health.fds",
        tonic: false,
        emit_deps: false,
    },
    DescriptorFixture {
        dir: "pbrs-grpc/proto",
        proto: "grpc/reflection/v1/reflection.proto",
        fds: "reflection.fds",
        tonic: false,
        emit_deps: false,
    },
    DescriptorFixture {
        dir: "pbrs-grpc/proto",
        proto: "google/rpc/status.proto",
        fds: "status.fds",
        tonic: false,
        emit_deps: false,
    },
    DescriptorFixture {
        dir: "pbrs-grpc/proto",
        proto: "google/rpc/error_details.proto",
        fds: "error_details.fds",
        tonic: false,
        emit_deps: false,
    },
    DescriptorFixture {
        dir: "protobuf-tonic/proto",
        proto: "hello.proto",
        fds: "hello.fds",
        tonic: true,
        emit_deps: false,
    },
];

fn generated_files(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut pending = vec![dir.to_path_buf()];
    let mut files = std::collections::BTreeMap::new();
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(next).expect("generated directory") {
            let path = entry.expect("generated file").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.insert(
                    path.strip_prefix(dir)
                        .expect("relative generated path")
                        .to_path_buf(),
                    std::fs::read(&path).expect("generated bytes"),
                );
            }
        }
    }
    files
}

fn apply_cargo_home(cmd: &mut Command) {
    if let Some(h) = std::env::var_os("CARGO_HOME") {
        cmd.env("CARGO_HOME", h);
    }
}

/// Keep the real PATH so `cc`/`cargo`/`rustc` stay resolvable. Prepend a
/// unique directory with a `protoc` shim that exits 127 so
/// `Command::new("protoc")` finds the shim first. Unique dir per call so
/// parallel tests never share a truncated shim. Does not rewrite HOME /
/// CARGO_HOME / RUSTUP_HOME.
fn path_without_protoc() -> OsString {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SHIM_SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SHIM_SEQ.fetch_add(1, Ordering::Relaxed);
    let shim_dir =
        std::env::temp_dir().join(format!("pbrs-hide-protoc-{}-{}", std::process::id(), n));
    std::fs::create_dir_all(&shim_dir).expect("hide-protoc dir");
    let shim = shim_dir.join("protoc");
    let tmp = shim_dir.join(format!(".protoc.{n}.tmp"));
    std::fs::write(&tmp, "#!/bin/sh\nexit 127\n").expect("write protoc shim");
    let mut perms = std::fs::metadata(&tmp)
        .expect("shim metadata")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&tmp, perms).expect("chmod protoc shim");
    std::fs::rename(&tmp, &shim).expect("install protoc shim");
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![shim_dir];
    dirs.extend(std::env::split_paths(&path));
    std::env::join_paths(dirs).expect("join PATH")
}

/// First PATH entry is the one `/usr/bin/env protoc` finds.
fn path_has_protoc(path: &OsStr) -> bool {
    std::env::split_paths(path)
        .next()
        .map(|dir| dir.join("protoc").exists() || dir.join("protoc.exe").exists())
        .unwrap_or(false)
}

fn env_protoc_runs(path: &OsStr) -> bool {
    // `/usr/bin/env` honors this Command's PATH, unlike a bare `protoc` lookup
    // that can still resolve via the parent process PATH.
    Command::new("/usr/bin/env")
        .arg("protoc")
        .arg("--version")
        .env("PATH", path)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn env_cc_runs(path: &OsStr) -> bool {
    Command::new("/usr/bin/env")
        .arg("cc")
        .arg("--version")
        .env("PATH", path)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn assert_filtered_path(path: &OsStr) {
    assert!(
        std::env::split_paths(path).any(|d| d.join("cargo").exists() || d.join("rustc").exists()),
        "PATH filter dropped cargo/rustc"
    );
    assert!(
        path_has_protoc(path),
        "shim PATH must start with a protoc shim"
    );
    assert!(
        !env_protoc_runs(path),
        "protoc still runs on the filtered PATH"
    );
    assert!(
        env_cc_runs(path)
            || std::env::split_paths(path)
                .any(|d| d.join("cc").exists() || d.join("cc.exe").exists()),
        "PATH hid cc; keep the real PATH and prepend a failing protoc shim"
    );
}

fn dump(out: &Output) -> String {
    format!(
        "status={}\nstdout:\n{}\nstderr:\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn cargo_output(command: &mut Command, context: &str) -> Output {
    let _guard = CARGO_MUTEX.lock().expect("consumer Cargo lock");
    command
        .output()
        .unwrap_or_else(|err| panic!("{context}: {err}"))
}

fn cargo_run(dir: &Path, path: Option<&OsStr>, quiet: bool) -> Output {
    let mut cmd = Command::new("cargo");
    cmd.arg("run").arg("--offline");
    if quiet {
        cmd.arg("--quiet");
    }
    // Share compatible consumer artifacts without sharing the outer Cargo lock.
    // The cold no-protoc checks below still use unique, empty targets.
    cmd.current_dir(dir)
        .env(
            "CARGO_TARGET_DIR",
            repo_root().join("target/integration-consumers"),
        )
        .env("CARGO_TERM_COLOR", "never");
    apply_cargo_home(&mut cmd);
    if let Some(p) = path {
        // PROTOC would still find the compiler that the filtered PATH hides.
        cmd.env("PATH", p).env_remove("PROTOC");
    }
    cargo_output(&mut cmd, "cargo run")
}

fn cargo_run_with_args(dir: &Path, args: &[&OsStr]) -> Output {
    let mut cmd = Command::new("cargo");
    cmd.args(["run", "--offline", "--quiet", "--"])
        .args(args)
        .current_dir(dir)
        .env(
            "CARGO_TARGET_DIR",
            repo_root().join("target/integration-consumers"),
        )
        .env("CARGO_TERM_COLOR", "never");
    apply_cargo_home(&mut cmd);
    cargo_output(&mut cmd, "cargo run with args")
}

fn cargo_check_pkg(pkg: &str, target_dir: &Path, path: Option<&OsStr>) -> Output {
    // Unique CARGO_TARGET_DIR: a cached workspace OUT_DIR is not proof that
    // build.rs ran without protoc.
    let mut cmd = Command::new("cargo");
    cmd.arg("check")
        .arg("-p")
        .arg(pkg)
        .arg("--offline")
        .arg("--lib")
        .current_dir(repo_root())
        .env("CARGO_TARGET_DIR", target_dir)
        .env("CARGO_TERM_COLOR", "never");
    apply_cargo_home(&mut cmd);
    if let Some(p) = path {
        // PROTOC would still find the compiler that the filtered PATH hides.
        cmd.env("PATH", p).env_remove("PROTOC");
    }
    cargo_output(&mut cmd, "cargo check")
}

fn assert_build_failed_without_protoc(out: &Output) {
    let text = dump(out);
    assert!(!out.status.success(), "must fail without protoc:\n{text}");
    assert!(
        !text.contains("linker `cc` not found"),
        "failure should be the build script / protoc path, not a skipped test:\n{text}"
    );
    assert!(
        text.contains("failed to run custom build command")
            || text.contains("compile_protos")
            || text.contains("codegen")
            || text.contains("parse error"),
        "failure should be the build script / protoc path, not a skipped test:\n{text}"
    );
}

fn assert_stdout_hello_ada(out: &Output) {
    assert!(out.status.success(), "consumer failed:\n{}", dump(out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        stdout.trim(),
        "hello ada",
        "expected SayHello reply content, got:\n{}",
        dump(out)
    );
    println!("{}", stdout.trim());
}

fn write_hello_proto(dir: &Path) {
    std::fs::write(dir.join("hello.proto"), HELLO_PROTO).unwrap();
}

fn write_native_consumer(dir: &Path) {
    let root = repo_root();
    write_hello_proto(dir);
    std::fs::write(
        dir.join("build.rs"),
        r#"fn main() {
    pbrs::codegen::Config::new()
        .emit_kernel_stubs(true)
        .compile_protos(&["hello.proto"], &["."])
        .expect("compile_protos");
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"pbrs-onboarding-native\"\nversion = \"0.0.1\"\nedition = \"2021\"\n[workspace]\n[dependencies]\npbrs = {{ path = \"{root}\" }}\npbrs-grpc = {{ path = \"{root}/pbrs-grpc\" }}\ntokio = {{ version = \"1\", features = [\"rt-multi-thread\", \"macros\", \"net\", \"time\", \"sync\"] }}\n[build-dependencies]\npbrs = {{ path = \"{root}\" }}\n",
            root = root.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("src/main.rs"), NATIVE_MAIN).unwrap();
}

fn write_tonic_consumer(dir: &Path) {
    let root = repo_root();
    write_hello_proto(dir);
    std::fs::write(
        dir.join("build.rs"),
        r#"fn main() {
    pbrs::codegen::Config::new()
        .emit_tonic_stubs(true)
        .compile_protos(&["hello.proto"], &["."])
        .expect("compile_protos");
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"pbrs-onboarding-tonic\"\nversion = \"0.0.1\"\nedition = \"2021\"\n[workspace]\n[dependencies]\npbrs = {{ path = \"{root}\" }}\nprotobuf-tonic = {{ path = \"{root}/protobuf-tonic\" }}\ntonic = {{ version = \"0.14\", default-features = false, features = [\"transport\", \"codegen\", \"router\", \"gzip\"] }}\ntokio = {{ version = \"1\", features = [\"rt-multi-thread\", \"macros\", \"net\", \"time\", \"sync\"] }}\ntokio-stream = {{ version = \"0.1\", features = [\"net\"] }}\nhttp = \"1\"\n[build-dependencies]\npbrs = {{ path = \"{root}\" }}\n",
            root = root.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("src/main.rs"), TONIC_MAIN).unwrap();
}

const FOUR_SHAPES_MAIN: &str = r#"include!(concat!(env!("OUT_DIR"), "/hello.rs"));
use pbrs_grpc::{Request, Response, Router, Status, Streaming};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpListener;

struct MyGreeter;

fn name_of(req: &HelloRequest) -> String {
    req.name().to_str().unwrap_or_default().to_owned()
}

fn reply(msg: impl Into<String>) -> HelloReply {
    let mut r = HelloReply::new();
    r.set_message(msg.into());
    r
}

impl Greeter for MyGreeter {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let name = name_of(request.get_ref());
        Ok(Response::new(reply(format!("hello {name}"))))
    }

    async fn client_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let mut stream = request.into_inner();
        let mut names = Vec::new();
        while let Some(req) = stream.message().await? {
            names.push(name_of(&req));
        }
        Ok(Response::new(reply(format!("hello {}", names.join(", ")))))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let name = name_of(request.get_ref());
        let (tx, stream) = Streaming::channel(4);
        tokio::spawn(async move {
            for i in 1..=3 {
                if tx.send(reply(format!("hello {name} #{i}"))).await.is_err() {
                    break;
                }
            }
        });
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(4);
        tokio::spawn(async move {
            while let Ok(Some(req)) = inbound.message().await {
                let name = name_of(&req);
                if tx.send(reply(format!("hello {name}"))).await.is_err() {
                    break;
                }
            }
        });
        Ok(Response::new(stream))
    }
}

#[tokio::main]
async fn main() -> Result<(), Status> {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
    let addr = listener.local_addr()?;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        Router::new()
            .add_service(GreeterServer::new(MyGreeter))
            .serve_with_shutdown(listener, async {
                let _ = shutdown_rx.await;
            })
            .await
            .ok();
    });

    let mut client = None;
    for _ in 0..80 {
        if let Ok(c) = GreeterClient::connect(addr).await {
            client = Some(c);
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let client = client.ok_or_else(|| Status::unavailable("connect failed"))?;

    // 1. Unary
    let mut req1 = HelloRequest::new();
    req1.set_name("ada");
    let resp1 = client.say_hello(Request::new(req1)).await?;
    println!("[unary] {}", resp1.get_ref().message().to_str().unwrap_or_default());

    // 2. Client-streaming
    let (tx2, call2) = client.client_hello(Request::new(()));
    let mut req2a = HelloRequest::new();
    req2a.set_name("grace");
    tx2.send(req2a).await?;
    let mut req2b = HelloRequest::new();
    req2b.set_name("alan");
    tx2.send(req2b).await?;
    tx2.close();
    let resp2 = call2.await?;
    println!("[client_streaming] {}", resp2.get_ref().message().to_str().unwrap_or_default());

    // 3. Server-streaming
    let mut req3 = HelloRequest::new();
    req3.set_name("edsger");
    let mut stream3 = client.server_hello(Request::new(req3)).await?.into_inner();
    let mut msgs3 = Vec::new();
    while let Some(msg) = stream3.message().await? {
        msgs3.push(msg.message().to_str().unwrap_or_default().to_owned());
    }
    println!("[server_streaming] {}", msgs3.join(", "));

    // 4. Bidi-streaming
    let (tx4, call4) = client.stream_hello(Request::new(()));
    let mut stream4 = call4.await?.into_inner();
    let mut req4 = HelloRequest::new();
    req4.set_name("barbara");
    tx4.send(req4).await?;
    tx4.close();
    let mut msgs4 = Vec::new();
    while let Some(msg) = stream4.message().await? {
        msgs4.push(msg.message().to_str().unwrap_or_default().to_owned());
    }
    println!("[bidi_streaming] {}", msgs4.join(", "));

    // Clean server shutdown
    let _ = shutdown_tx.send(());
    let _ = server.await;
    println!("[shutdown] clean shutdown complete");

    Ok(())
}
"#;

const PACKAGED_GREETER_CONSUMER_MAIN: &str = r#"
use pbrs_grpc_example_greeter::{
    greeter, say_hello, say_hello_bidi_stream, say_hello_server_stream, say_hello_stream, serve,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let live = serve().await?;
    let client = greeter(live.addr).await?;

    let unary = say_hello(&client, "ada").await?;
    println!("[unary] {unary}");

    let upload = say_hello_stream(&client, ["grace", "alan"]).await?;
    println!("[client_streaming] {upload}");

    let download = say_hello_server_stream(&client, "edsger").await?;
    println!("[server_streaming] {}", download.join(", "));

    let bidi = say_hello_bidi_stream(&client, ["barbara"]).await?;
    println!("[bidi_streaming] {}", bidi.join(", "));

    live.shutdown().await;
    println!("[shutdown] clean shutdown complete");
    Ok(())
}
"#;

const PRODUCTION_CONSUMER_MAIN: &str = r#"
use pbrs_grpc::health::ServingStatus;
use pbrs_grpc::Code;
use pbrs_grpc_example_greeter::production::{run_local_fixture_demo, FixtureMode};
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let fixtures = args.next().expect("local fixture directory");
    let mode = match args.next().as_deref() {
        Some("tls") => FixtureMode::Tls,
        Some("mtls") => FixtureMode::Mtls,
        other => panic!("unknown mode: {other:?}"),
    };
    let result = run_local_fixture_demo(std::path::Path::new(&fixtures), mode).await?;
    assert_eq!(result.auth_failure, Code::Unauthenticated);
    assert_eq!(result.ready, ServingStatus::Serving);
    assert_eq!(result.greeting, "hello ada");
    assert_eq!(result.upload_reply, "hello ada, grace");
    assert_eq!(result.download_replies, ["hello ada #1", "hello ada #2", "hello ada #3"]);
    assert_eq!(result.bidi_replies, ["hello ada", "hello grace"]);
    assert_eq!(result.stream_overflow, Code::ResourceExhausted);
    assert_eq!(result.overload, Code::ResourceExhausted);
    assert_eq!(result.recovered, "hello after");
    assert_eq!(result.not_ready, ServingStatus::NotServing);
    assert_eq!(result.active_before_drain, 1);
    assert!(matches!(result.inflight_end, Code::Unavailable | Code::Cancelled));
    assert!(result.drain_elapsed < Duration::from_secs(2), "{:?}", result.drain_elapsed);
    assert_eq!(result.drain.active_uploads, 0);
    assert_eq!(result.drain.active_producers, 0);
    assert_eq!(result.drain.allocated_bytes, 0);
    println!("[{mode:?}] overload, readiness and bounded drain verified");
    Ok(())
}
"#;

fn write_four_shapes_consumer(dir: &Path) {
    let root = repo_root();
    let proto_content = std::fs::read_to_string(root.join("examples/greeter/proto/hello.proto"))
        .expect("read greeter hello.proto");
    std::fs::write(dir.join("hello.proto"), proto_content).unwrap();
    std::fs::write(
        dir.join("build.rs"),
        r#"fn main() {
    pbrs::codegen::compile_protos(&["hello.proto"], &["."]).expect("compile_protos");
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"pbrs-onboarding-four-shapes\"\nversion = \"0.0.1\"\nedition = \"2021\"\n[workspace]\n[dependencies]\npbrs = {{ path = \"{root}\" }}\npbrs-grpc = {{ path = \"{root}/pbrs-grpc\" }}\ntokio = {{ version = \"1\", features = [\"rt-multi-thread\", \"macros\", \"net\", \"time\", \"sync\"] }}\n[build-dependencies]\npbrs = {{ path = \"{root}\" }}\n",
            root = root.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("src/main.rs"), FOUR_SHAPES_MAIN).unwrap();
}

fn write_packaged_greeter_consumer(dir: &Path, name: &str) {
    let root = repo_root();
    std::fs::write(
        dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2021\"\n[workspace]\n[dependencies]\npbrs = {{ path = \"{root}\" }}\npbrs-grpc = {{ path = \"{root}/pbrs-grpc\" }}\npbrs-grpc-example-greeter = {{ path = \"{root}/examples/greeter\" }}\ntokio = {{ version = \"1\", features = [\"rt-multi-thread\", \"macros\", \"net\", \"time\", \"sync\"] }}\n",
            root = root.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("src/main.rs"), PACKAGED_GREETER_CONSUMER_MAIN).unwrap();
}

/// Extract executable Rust by a stable fence ID, independent of surrounding prose.
fn operation_recipes(guide: &str) -> String {
    const IDS: &[&str] = &[
        "health",
        "readiness",
        "reflection",
        "rich_error",
        "inspect_error",
        "from_io",
    ];
    let mut blocks = std::collections::BTreeMap::new();
    let mut active: Option<String> = None;
    let mut code = String::new();
    for line in guide.lines() {
        if let Some(id) = line.trim().strip_prefix("```rust recipe=") {
            assert!(active.is_none(), "nested operation recipe");
            assert!(IDS.contains(&id), "unexercised operation recipe: {id}");
            active = Some(id.to_owned());
        } else if line.trim() == "```" && active.is_some() {
            let id = active.take().unwrap();
            assert!(
                blocks
                    .insert(id.clone(), std::mem::take(&mut code))
                    .is_none(),
                "duplicate operation recipe: {id}"
            );
        } else if active.is_some() {
            code.push_str(line);
            code.push('\n');
        }
    }
    assert!(active.is_none(), "unclosed operation recipe");
    let mut source = String::new();
    for id in IDS {
        let code = blocks
            .get(*id)
            .unwrap_or_else(|| panic!("missing operation recipe: {id}"));
        source.push_str(&format!("mod {id} {{\n{code}\n}}\n"));
    }
    source.push_str(OPERATIONS_CONSUMER_MAIN);
    source
}

const OPERATIONS_CONSUMER_MAIN: &str = r#"
use pbrs_grpc::{Channel, Code, Request, Router, Status};
use pbrs_grpc::health::{HealthCheckRequest, HealthClient, ServingStatus};
use pbrs_grpc::reflection::{ServerReflectionClient, ServerReflectionRequest};
use pbrs_grpc_example_greeter::{GreeterClient, GreeterServer, HelloRequest, MyGreeter};
use std::time::Duration;

struct ConnectionTask(tokio::task::JoinHandle<Result<(), Status>>);
impl Drop for ConnectionTask {
    fn drop(&mut self) { self.0.abort(); }
}

async fn connect(router: Router) -> Result<(Channel, ConnectionTask), Status> {
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let task = ConnectionTask(tokio::spawn(router.serve_connection(server_io)));
    Ok((Channel::from_io(client_io, "guide-test").await?, task))
}

async fn exercise() -> Result<(), Status> {
    let (router, reporter) = health::health_router();
    let (channel, _health_task) = connect(router).await?;
    let health_client = HealthClient::new(channel);
    let mut request = HealthCheckRequest::new();
    request.set_service(GreeterServer::<MyGreeter>::NAME);
    assert_eq!(health_client.check(Request::new(request.clone())).await?.into_inner().status(), ServingStatus::Serving);
    let mut watch = health_client.watch(Request::new(request.clone())).await?.into_inner();
    assert_eq!(watch.message().await?.unwrap().status(), ServingStatus::Serving);
    readiness::mark_not_ready(&reporter);
    assert_eq!(watch.message().await?.unwrap().status(), ServingStatus::NotServing);
    assert_eq!(health_client.check(Request::new(request)).await?.into_inner().status(), ServingStatus::NotServing);
    assert_eq!(reporter.status(""), Some(ServingStatus::NotServing));
    drop(watch);

    let (channel, _reflection_task) = connect(reflection::reflection_router()?).await?;
    let client = ServerReflectionClient::new(channel);
    let (sender, call) = client.server_reflection_info(Request::new(()));
    let mut responses = call.await?.into_inner();
    let mut request = ServerReflectionRequest::new();
    request.set_list_services("");
    sender.send(request).await.map_err(|error| Status::internal(error.to_string()))?;
    let response = responses.message().await?.unwrap();
    assert!(response.list_services_response().service().iter()
        .any(|service| service.name().to_str().unwrap() == GreeterServer::<MyGreeter>::NAME));
    let mut request = ServerReflectionRequest::new();
    request.set_file_containing_symbol(GreeterServer::<MyGreeter>::NAME);
    sender.send(request).await.map_err(|error| Status::internal(error.to_string()))?;
    sender.close();
    let response = responses.message().await?.unwrap();
    assert!(response.has_file_descriptor_response());
    assert!(!response.file_descriptor_response().file_descriptor_proto().is_empty());
    assert!(responses.message().await?.is_none());

    let rich_status = rich_error::quota_status()?;
    let router = Router::new().add_service(GreeterServer::new(MyGreeter))
        .intercept(move |_: &mut pbrs_grpc::Rpc| Err(rich_status.clone()));
    let (channel, _error_task) = connect(router).await?;
    let client = GreeterClient::new(channel);
    let mut request = HelloRequest::new();
    request.set_name("ada");
    let status = client.say_hello(Request::new(request)).await.unwrap_err();
    assert_eq!(status.code(), Code::ResourceExhausted);
    assert_eq!(status.message(), "quota exceeded");
    assert_eq!(status.error_info().unwrap().reason().to_str().unwrap(), "RATE_LIMITED");
    assert_eq!(status.error_info().unwrap().domain().to_str().unwrap(), "api.example.com");
    assert_eq!(status.retry_delay(), Some(Duration::from_secs(5)));
    assert_eq!(inspect_error::invalid_fields(&status), ["user_id"]);
    assert_eq!(status.bad_request().unwrap().field_violations().get(0).unwrap()
        .description().to_str().unwrap(), "must be positive");

    from_io::greeter_in_process().await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Status> {
    tokio::time::timeout(Duration::from_secs(5), exercise()).await
        .map_err(|_| Status::deadline_exceeded())??;
    println!("[operations] health/watch, reflection/descriptors, rich errors and from_io verified");
    Ok(())
}
"#;

#[test]
fn operations_guide_recipes_compile_run_and_reject_api_drift() {
    let guide = std::fs::read_to_string(repo_root().join("docs/guides/operations.md")).unwrap();
    let source = operation_recipes(&guide);
    let prose_rewrite = format!(
        "A rewritten introduction outside all code fences.\n\n{guide}\nAdditional editorial context.\n"
    );
    let rewritten_source = operation_recipes(&prose_rewrite);
    assert_eq!(
        source, rewritten_source,
        "prose must not affect executable recipes"
    );

    let tmp = scratch_unique("pbrs-onboarding-operations");
    std::fs::create_dir_all(tmp.join("src")).unwrap();
    write_packaged_greeter_consumer(&tmp, "pbrs-onboarding-operations");
    // Explicitly select the documented Tokio API feature, without relying on
    // a workspace dependency to happen to enable duplex I/O for the consumer.
    let manifest = std::fs::read_to_string(tmp.join("Cargo.toml")).unwrap();
    std::fs::write(
        tmp.join("Cargo.toml"),
        manifest.replace("\"sync\"]", "\"sync\", \"io-util\"]"),
    )
    .unwrap();
    std::fs::write(tmp.join("src/main.rs"), rewritten_source).unwrap();
    let out = cargo_run(&tmp, None, true);
    assert!(
        out.status.success(),
        "extracted guide consumer failed:\n{}",
        dump(&out)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains(
        "[operations] health/watch, reflection/descriptors, rich errors and from_io verified"
    ));

    let mutation = guide.replacen(
        "health_reporter.set_serving",
        "health_reporter.nonexistent_guide_method",
        1,
    );
    assert_ne!(mutation, guide, "mutation must reach an extracted recipe");
    std::fs::write(tmp.join("src/main.rs"), operation_recipes(&mutation)).unwrap();
    let mut command = Command::new("cargo");
    command
        .args(["check", "--offline", "--quiet"])
        .current_dir(&tmp)
        .env(
            "CARGO_TARGET_DIR",
            repo_root().join("target/integration-consumers"),
        )
        .env("CARGO_TERM_COLOR", "never");
    apply_cargo_home(&mut command);
    let bad = cargo_output(&mut command, "check deliberate guide API mutation");
    assert!(
        !bad.status.success(),
        "a nonexistent method must fail type checking"
    );
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("nonexistent_guide_method"),
        "failure must diagnose the mutated API:\n{}",
        dump(&bad)
    );
}

fn generate_hello(out: &Path, mut cfg: pbrs::codegen::Config) -> String {
    std::fs::create_dir_all(out).unwrap();
    let proto_dir = out.join("proto");
    std::fs::create_dir_all(&proto_dir).unwrap();
    std::fs::write(proto_dir.join("hello.proto"), HELLO_PROTO).unwrap();
    cfg.out_dir(out)
        .compile_protos(&[&proto_dir.join("hello.proto")], &[&proto_dir])
        .expect("compile_protos");
    std::fs::read_to_string(out.join("hello.rs")).expect("hello.rs")
}

#[test]
fn native_grpc_consumer_says_hello_ada() {
    let tmp = scratch("pbrs-onboarding-native");
    write_native_consumer(&tmp);
    let no_protoc = path_without_protoc();
    assert_filtered_path(&no_protoc);
    assert_build_failed_without_protoc(&cargo_run(&tmp, Some(&no_protoc), false));
    assert_stdout_hello_ada(&cargo_run(&tmp, None, true));
}

#[test]
fn tonic_consumer_says_hello_ada() {
    let tmp = scratch("pbrs-onboarding-tonic");
    write_tonic_consumer(&tmp);
    let no_protoc = path_without_protoc();
    assert_filtered_path(&no_protoc);
    assert_build_failed_without_protoc(&cargo_run(&tmp, Some(&no_protoc), false));
    assert_stdout_hello_ada(&cargo_run(&tmp, None, true));
}

#[test]
fn core_builds_without_protoc() {
    let no_protoc = path_without_protoc();
    assert_filtered_path(&no_protoc);
    let target = scratch("pbrs-onboarding-core-noprotoc");
    let out = cargo_check_pkg("pbrs", &target, Some(&no_protoc));
    assert!(
        out.status.success(),
        "pbrs must build from bundled FDS without protoc:\n{}",
        dump(&out)
    );
    assert!(!env_protoc_runs(&no_protoc));
}

fn is_legacy_pkg_build_entry(entry_name: &str, pkg: &str) -> bool {
    entry_name
        .strip_prefix(pkg)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|hash| !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn has_pkg_build_entry(build_dir: &Path, pkg: &str) -> bool {
    if !build_dir.exists() {
        return false;
    }
    if build_dir.join(pkg).exists() {
        return true;
    }
    std::fs::read_dir(build_dir)
        .expect("build directory")
        .any(|entry| {
            let name = entry.expect("build entry").file_name();
            name.to_str()
                .is_some_and(|s| is_legacy_pkg_build_entry(s, pkg))
        })
}

/// Collects build-script `out` directories for `pkg` across Cargo layouts:
/// - Cargo <= 1.99: `<profile>/build/<pkg>-<hash>/out`
/// - Cargo >= 1.100: `<profile>/build/<pkg>/<hash>/out`
fn pkg_build_out_dirs(build_dir: &Path, pkg: &str) -> Vec<PathBuf> {
    let mut outs = Vec::new();
    if !build_dir.exists() {
        return outs;
    }
    let nested = build_dir.join(pkg);
    if nested.is_dir() {
        for entry in std::fs::read_dir(&nested).expect("nested package build directory") {
            let unit = entry.expect("nested build unit").path();
            let out = unit.join("out");
            if out.is_dir() {
                outs.push(out);
            }
        }
    }
    for entry in std::fs::read_dir(build_dir).expect("build directory") {
        let entry = entry.expect("build entry");
        if entry
            .file_name()
            .to_str()
            .is_some_and(|s| is_legacy_pkg_build_entry(s, pkg))
        {
            let out = entry.path().join("out");
            if out.is_dir() {
                outs.push(out);
            }
        }
    }
    outs
}

#[test]
fn pkg_build_helpers_support_flat_and_nested_cargo_layouts() {
    let tmp = scratch_unique("pbrs-onboarding-build-layout");

    // Cargo <= 1.99 flat layout: build/<pkg>-<hash>/out/...
    let flat = tmp.join("flat/debug/build");
    std::fs::create_dir_all(flat.join("pbrs-grpc-1327ad05ac06ff42/out")).unwrap();
    std::fs::write(
        flat.join("pbrs-grpc-1327ad05ac06ff42/out/hello.rs"),
        b"// ok",
    )
    .unwrap();
    assert!(has_pkg_build_entry(&flat, "pbrs-grpc"));
    assert!(!has_pkg_build_entry(&flat, "pbrs"));
    assert!(!has_pkg_build_entry(&flat, "protobuf-tonic"));
    assert!(
        pkg_build_out_dirs(&flat, "pbrs-grpc")
            .iter()
            .any(|out| out.join("hello.rs").is_file())
    );
    assert!(pkg_build_out_dirs(&flat, "pbrs").is_empty());

    // Cargo >= 1.100 nested layout: build/<pkg>/<hash>/out/...
    let nested = tmp.join("nested/debug/build");
    std::fs::create_dir_all(nested.join("pbrs-grpc/1327ad05ac06ff42/out")).unwrap();
    std::fs::write(
        nested.join("pbrs-grpc/1327ad05ac06ff42/out/libpbrs_grpc.rlib"),
        b"",
    )
    .unwrap();
    std::fs::create_dir_all(nested.join("pbrs-grpc/93ca4dfe2126f609/run")).unwrap();
    std::fs::create_dir_all(nested.join("pbrs-grpc/93ca4dfe2126f609/out")).unwrap();
    std::fs::write(
        nested.join("pbrs-grpc/93ca4dfe2126f609/out/hello.rs"),
        b"// ok",
    )
    .unwrap();
    assert!(has_pkg_build_entry(&nested, "pbrs-grpc"));
    assert!(!has_pkg_build_entry(&nested, "pbrs"));
    assert!(!has_pkg_build_entry(&nested, "protobuf-tonic"));
    assert!(
        pkg_build_out_dirs(&nested, "pbrs-grpc")
            .iter()
            .any(|out| out.join("hello.rs").is_file())
    );
    assert!(pkg_build_out_dirs(&nested, "pbrs").is_empty());
}

#[test]
fn adapters_build_cold_from_descriptor_sets_without_protoc() {
    let no_protoc = path_without_protoc();
    assert_filtered_path(&no_protoc);
    let target = scratch_unique("pbrs-onboarding-adapters-noprotoc").join("build");
    assert!(
        !target.exists(),
        "cold target must not contain cached artifacts"
    );
    for pkg in ["pbrs-grpc", "protobuf-tonic"] {
        let build_dir = target.join("debug/build");
        assert!(
            !has_pkg_build_entry(&build_dir, pkg),
            "{pkg} must not already have a build script in the shared target"
        );
        let ok = cargo_check_pkg(pkg, &target, Some(&no_protoc));
        assert!(
            ok.status.success(),
            "{pkg} must check without protoc on PATH:\n{}",
            dump(&ok)
        );
        assert!(
            pkg_build_out_dirs(&build_dir, pkg)
                .iter()
                .any(|out| out.join("hello.rs").is_file()),
            "{pkg} cold check did not generate hello.rs"
        );
    }
}

#[test]
#[ignore = "requires pinned protoc 35.1; required conformance CI runs this test explicitly"]
fn adapter_descriptor_sets_match_pinned_protoc_and_generated_output() {
    let root = repo_root();
    let compiler = root.join("target/conformance-build/protoc");
    let version = Command::new(&compiler)
        .arg("--version")
        .output()
        .expect("pinned protoc 35.1");
    assert!(
        version.status.success(),
        "pinned protoc failed:\n{}",
        dump(&version)
    );
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        "libprotoc 35.1"
    );

    let tmp = scratch_unique("pbrs-onboarding-fds-parity");
    for (index, fixture) in DESCRIPTOR_FIXTURES.iter().enumerate() {
        let include = root.join(fixture.dir);
        let source = include.join(fixture.proto);
        let checked = include.join(fixture.fds);
        let out = tmp.join(format!("{index}"));
        std::fs::create_dir_all(&out).unwrap();
        let fresh = out.join("fresh.fds");
        let protoc = Command::new(&compiler)
            .arg("--include_imports")
            .arg("--include_source_info")
            .arg(format!("--descriptor_set_out={}", fresh.display()))
            .arg("-I")
            .arg(&include)
            .arg(fixture.proto)
            .output()
            .expect("compile pinned descriptor");
        assert!(
            protoc.status.success(),
            "{}:\n{}",
            source.display(),
            dump(&protoc)
        );
        assert_eq!(
            std::fs::read(&checked).expect("checked-in descriptor set"),
            std::fs::read(&fresh).expect("fresh descriptor set"),
            "descriptor drift for {}",
            source.display()
        );

        let from_proto = out.join("protoc");
        let from_set = out.join("descriptor");
        let mut cfg = pbrs::codegen::Config::new();
        cfg.protoc_path(&compiler)
            .out_dir(&from_proto)
            .include_source_info(true);
        if fixture.tonic {
            cfg.emit_tonic_stubs(true);
        } else {
            cfg.emit_kernel_stubs(true);
        }
        if fixture.emit_deps {
            cfg.emit_deps(true);
        }
        cfg.compile_protos(&[&source], &[&include])
            .expect("protoc generation");
        cfg.out_dir(&from_set)
            .compile_descriptor_set(&checked, &[&source], &[&include])
            .expect("checked descriptor generation");
        assert_eq!(
            generated_files(&from_proto),
            generated_files(&from_set),
            "layout or bytes differ for {}",
            source.display()
        );
        if fixture.fds == "reflection.fds" {
            let generated =
                std::fs::read_to_string(from_set.join("reflection.rs")).expect("reflection docs");
            assert!(
                generated.contains(
                    "The message sent by the client when calling ServerReflectionInfo method"
                ),
                "source comments were lost"
            );
        }
    }
}

struct PackWorkspace {
    directory: PathBuf,
    root: PathBuf,
}

impl Drop for PackWorkspace {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.directory) {
            eprintln!("failed to remove staged package workspace: {err}");
        }
    }
}

fn copy_package_tree(source: &Path, destination: &Path) {
    std::fs::create_dir_all(destination).expect("staged package directory");
    for entry in std::fs::read_dir(source).expect("package source directory") {
        let entry = entry.expect("package source entry");
        let name = entry.file_name();
        if name == OsStr::new(".git") || name == OsStr::new("target") {
            continue;
        }
        let to = destination.join(name);
        if entry.file_type().expect("package source type").is_dir() {
            copy_package_tree(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).expect("copy staged package file");
        }
    }
}

fn stage_offline_workspace(core_archive: &Path) -> PackWorkspace {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let directory = loop {
        let dir = std::env::temp_dir().join(format!(
            "pbrs-package-stage-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => panic!("create staged package workspace {}: {err}", dir.display()),
        }
    };
    let mut staged = PackWorkspace {
        directory,
        root: PathBuf::new(),
    };
    staged.root = unpack_offline(core_archive, &staged.directory);
    let root = repo_root();
    std::fs::copy(root.join("Cargo.toml"), staged.root.join("Cargo.toml"))
        .expect("stage workspace manifest");
    std::fs::copy(root.join("Cargo.lock"), staged.root.join("Cargo.lock"))
        .expect("stage workspace lockfile");
    for package in [
        "pbrs-grpc",
        "protobuf-tonic",
        "protobuf-tonic-build",
        "protobuf-tonic-derive",
        "examples/greeter",
        "examples/axum-cohost",
        "examples/tonic-ports",
    ] {
        copy_package_tree(&root.join(package), &staged.root.join(package));
    }
    staged
}

/// Point an adapter's requirements on our other crates at the staged workspace.
fn patch_staged(command: &mut Command, pkg: &str, workspace: &Path) {
    let core = workspace.to_path_buf();
    let derive = workspace.join("protobuf-tonic-derive");
    let mut patches = vec![("pbrs", core)];
    if pkg == "protobuf-tonic" {
        patches.push(("protobuf-tonic-derive", derive));
    }
    for (name, path) in patches {
        command.arg("--config").arg(format!(
            "patch.crates-io.{name}.path=\"{}\"",
            path.display()
        ));
    }
}

fn pack_offline(
    pkg: &str,
    target: &Path,
    descriptors: &[&str],
    workspace: Option<&Path>,
) -> PathBuf {
    let root = repo_root();
    let base = workspace.unwrap_or(&root);
    let mut list = Command::new("cargo");
    list.args([
        "package",
        "-p",
        pkg,
        "--list",
        "--offline",
        "--no-verify",
        "--allow-dirty",
    ])
    .current_dir(base)
    .env("CARGO_TARGET_DIR", target)
    .env("CARGO_TERM_COLOR", "never");
    if let Some(workspace) = workspace {
        patch_staged(&mut list, pkg, workspace);
    }
    apply_cargo_home(&mut list);
    let listed = cargo_output(&mut list, "cargo package --list");
    assert!(
        listed.status.success(),
        "{pkg} list failed:\n{}",
        dump(&listed)
    );
    let manifest = String::from_utf8_lossy(&listed.stdout);
    for descriptor in descriptors {
        assert!(
            manifest.lines().any(|name| name == *descriptor),
            "{pkg} package omits {descriptor}:\n{manifest}"
        );
    }

    let mut package = Command::new("cargo");
    package
        .args([
            "package",
            "-p",
            pkg,
            "--offline",
            "--no-verify",
            "--allow-dirty",
        ])
        .current_dir(base)
        .env("CARGO_TARGET_DIR", target)
        .env("CARGO_TERM_COLOR", "never");
    if let Some(workspace) = workspace {
        patch_staged(&mut package, pkg, workspace);
    }
    apply_cargo_home(&mut package);
    let packed = cargo_output(&mut package, "cargo package");
    assert!(
        packed.status.success(),
        "{pkg} pack failed:\n{}",
        dump(&packed)
    );
    let archives: Vec<_> = std::fs::read_dir(target.join("package"))
        .expect("package directory")
        .map(|e| e.expect("archive entry").path())
        .filter(|p| p.extension() == Some(OsStr::new("crate")))
        .collect();
    assert_eq!(archives.len(), 1, "{pkg} package archives: {archives:?}");
    archives.into_iter().next().expect("packed crate")
}

fn unpack_offline(crate_file: &Path, dest: &Path) -> PathBuf {
    std::fs::create_dir_all(dest).expect("unpack directory");
    let out = Command::new("tar")
        .arg("-xzf")
        .arg(crate_file)
        .current_dir(dest)
        .output()
        .expect("unpack crate");
    assert!(out.status.success(), "unpack failed:\n{}", dump(&out));
    let dirs: Vec<_> = std::fs::read_dir(dest)
        .expect("unpacked package")
        .map(|e| e.expect("unpacked entry").path())
        .filter(|p| p.is_dir())
        .collect();
    assert_eq!(dirs.len(), 1, "unpacked crate directories: {dirs:?}");
    dirs.into_iter().next().expect("unpacked source")
}

#[test]
fn packed_core_and_both_adapters_build_cold_without_protoc() {
    let tmp = scratch_unique("pbrs-onboarding-cold-packed");
    let root_lock = repo_root().join("Cargo.lock");
    let lock_before = std::fs::read(&root_lock).expect("workspace lockfile");
    let pbrs_archive = pack_offline("pbrs", &tmp.join("pack-pbrs"), &[], None);
    let derive = pack_offline(
        "protobuf-tonic-derive",
        &tmp.join("pack-derive"),
        &["LICENSE-APACHE", "LICENSE-MIT"],
        None,
    );
    let unpack = tmp.join("unpacked");
    let pbrs = unpack_offline(&pbrs_archive, &unpack.join("pbrs"));
    // An adapter-only patch changes the root lockfile even when packaging
    // succeeds; keep that patch in an isolated copy of the workspace.
    let staged = stage_offline_workspace(&pbrs_archive);
    let grpc = pack_offline(
        "pbrs-grpc",
        &tmp.join("pack-grpc"),
        &[
            "proto/hello.fds",
            "proto/grpc_testing_test.fds",
            "proto/health.fds",
            "proto/reflection.fds",
            "proto/status.fds",
            "proto/error_details.fds",
            "tests/proto/kv.fds",
            "tests/proto/extend.fds",
        ],
        Some(&staged.root),
    );
    let tonic = pack_offline(
        "protobuf-tonic",
        &tmp.join("pack-tonic"),
        &["proto/hello.fds"],
        Some(&staged.root),
    );
    assert_eq!(
        std::fs::read(&root_lock).expect("workspace lockfile after packing"),
        lock_before,
        "offline package proof must not rewrite the source Cargo.lock"
    );
    drop(staged);
    let grpc = unpack_offline(&grpc, &unpack.join("grpc"));
    let tonic = unpack_offline(&tonic, &unpack.join("tonic"));
    let derive = unpack_offline(&derive, &unpack.join("derive"));
    let consumer = tmp.join("consumer");
    std::fs::create_dir_all(consumer.join("src")).unwrap();
    let consumer_proto = consumer.join("proto");
    std::fs::create_dir_all(&consumer_proto).unwrap();
    std::fs::copy(
        grpc.join("proto/hello.fds"),
        consumer_proto.join("hello.fds"),
    )
    .expect("packed native descriptor set");
    std::fs::copy(
        grpc.join("proto/hello.proto"),
        consumer_proto.join("hello.proto"),
    )
    .expect("packed native proto source");
    std::fs::write(
        consumer.join("Cargo.toml"),
        format!(
            "[package]\nname = \"pbrs-cold-packed-consumer\"\nversion = \"0.0.1\"\nedition = \"2024\"\n[workspace]\n[dependencies]\npbrs = {{ path = \"{}\" }}\npbrs-grpc = {{ path = \"{}\" }}\nprotobuf-tonic = {{ path = \"{}\" }}\ntonic = {{ version = \"0.14\", default-features = false, features = [\"transport\", \"codegen\", \"router\"] }}\n[build-dependencies]\npbrs = {{ path = \"{}\" }}\n[patch.crates-io]\npbrs = {{ path = \"{}\" }}\nprotobuf-tonic-derive = {{ path = \"{}\" }}\n",
            pbrs.display(),
            grpc.display(),
            tonic.display(),
            pbrs.display(),
            pbrs.display(),
            derive.display(),
        ),
    )
    .unwrap();
    std::fs::write(
        consumer.join("build.rs"),
        r#"fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR")?);
    pbrs::codegen::Config::new()
        .out_dir(out.join("native"))
        .emit_kernel_stubs(true)
        .compile_descriptor_set("proto/hello.fds", &["hello.proto"], &["proto"])?;
    pbrs::codegen::Config::new()
        .out_dir(out.join("tonic"))
        .emit_tonic_stubs(true)
        .compile_descriptor_set("proto/hello.fds", &["hello.proto"], &["proto"])?;
    Ok(())
}
"#,
    )
    .unwrap();
    std::fs::write(
        consumer.join("src/main.rs"),
        r#"mod native {
    include!(concat!(env!("OUT_DIR"), "/native/hello.rs"));
}
mod tonic_stubs {
    include!(concat!(env!("OUT_DIR"), "/tonic/hello.rs"));
}
fn main() {
    let mut native_request = native::HelloRequest::new();
    native_request.set_name("Ada");
    let mut tonic_request = tonic_stubs::HelloRequest::new();
    tonic_request.set_name("Ada");
    assert_eq!(native_request.name(), "Ada");
    assert_eq!(tonic_request.name(), "Ada");
    let status = pbrs_grpc::Status::from_code(pbrs_grpc::Code::Ok);
    assert!(status.is_ok());
    let _ = protobuf_tonic::ProtobufCodec::<(), ()>::default();
    let _ = pbrs::testdata::Person::new();
    println!("cold packed adapters and stubs ok");
}
"#,
    )
    .unwrap();
    let no_protoc = path_without_protoc();
    assert_filtered_path(&no_protoc);
    let cold_target = tmp.join("cold-build");
    assert!(!cold_target.exists(), "cold Cargo target must be new");
    let mut cargo = Command::new("cargo");
    cargo
        .args(["run", "--offline", "--quiet"])
        .current_dir(&consumer)
        .env("CARGO_TARGET_DIR", &cold_target)
        .env("CARGO_TERM_COLOR", "never")
        .env("PATH", &no_protoc)
        .env_remove("PROTOC");
    apply_cargo_home(&mut cargo);
    let run = cargo_output(&mut cargo, "run cold packed consumer");
    assert!(
        run.status.success(),
        "cold packed build failed:\n{}",
        dump(&run)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "cold packed adapters and stubs ok"
    );
    assert!(!env_protoc_runs(&no_protoc));
    let build = cold_target.join("debug/build");
    for pkg in ["pbrs-grpc", "protobuf-tonic"] {
        assert!(
            pkg_build_out_dirs(&build, pkg)
                .iter()
                .any(|out| out.join("hello.rs").is_file()),
            "cold packed build did not generate {pkg} hello.rs"
        );
    }
    assert!(
        pkg_build_out_dirs(&build, "pbrs-cold-packed-consumer")
            .iter()
            .any(|out| {
                out.join("native/hello.rs").is_file() && out.join("tonic/hello.rs").is_file()
            }),
        "the cold consumer did not generate both native and tonic service stubs"
    );
}

#[test]
fn codegen_stub_flavours_are_explicit() {
    let root = scratch("pbrs-onboarding-codegen");

    let kernel = generate_hello(&root.join("kernel"), pbrs::codegen::Config::new());
    assert!(
        kernel.contains("// --- gRPC stubs (pbrs-grpc kernel) ---"),
        "default compile_protos must emit kernel stubs"
    );
    assert!(kernel.contains("::pbrs_grpc"), "{kernel}");
    assert!(kernel.contains("Channel"), "{kernel}");
    assert!(
        !kernel.contains("protobuf_tonic::ProtobufCodec"),
        "default stubs must not be tonic"
    );

    let mut tonic_cfg = pbrs::codegen::Config::new();
    tonic_cfg.emit_tonic_stubs(true);
    let tonic = generate_hello(&root.join("tonic"), tonic_cfg);
    assert!(
        tonic.contains("protobuf_tonic::ProtobufCodec"),
        "emit_tonic_stubs(true) must use ProtobufCodec"
    );
    assert!(tonic.contains("tonic::client::Grpc"), "{tonic}");
    assert!(
        tonic.contains("// --- gRPC stubs (protobuf-tonic, not tonic-prost) ---"),
        "{tonic}"
    );
    assert!(
        !tonic.contains("// --- gRPC stubs (pbrs-grpc kernel) ---"),
        "tonic stubs must not include kernel stubs"
    );
    assert!(
        !tonic.contains("prost::Message"),
        "tonic stubs are not a prost::Message drop-in"
    );

    let mut none_cfg = pbrs::codegen::Config::new();
    none_cfg.emit_kernel_stubs(false);
    let none = generate_hello(&root.join("none"), none_cfg);
    assert!(none.contains("HelloRequest"), "{none}");
    assert!(
        !none.contains("protobuf_tonic::ProtobufCodec"),
        "messages-only must not emit tonic stubs"
    );
    assert!(
        !none.contains("// --- gRPC stubs (pbrs-grpc kernel) ---"),
        "messages-only must not emit kernel stubs"
    );
    assert!(!none.contains("tonic::client::Grpc"), "{none}");
}

#[test]
fn committed_hello_and_wkt_copies_match() {
    let root = repo_root();
    let groups: &[&[&str]] = &[
        &[
            "proto/hello.proto",
            "pbrs-grpc/proto/hello.proto",
            "protobuf-tonic/proto/hello.proto",
            "examples/greeter/proto/hello.proto",
        ],
        &[
            "proto/google/protobuf/any.proto",
            "pbrs-grpc/proto/google/protobuf/any.proto",
        ],
        &[
            "proto/google/protobuf/duration.proto",
            "pbrs-grpc/proto/google/protobuf/duration.proto",
        ],
        &[
            "proto/google/protobuf/empty.proto",
            "pbrs-grpc/proto/google/protobuf/empty.proto",
        ],
        &[
            "proto/google/protobuf/timestamp.proto",
            "pbrs-grpc/proto/google/protobuf/timestamp.proto",
        ],
        &[
            "proto/google/protobuf/wrappers.proto",
            "pbrs-grpc/proto/google/protobuf/wrappers.proto",
        ],
    ];
    for files in groups {
        let first = std::fs::read(root.join(files[0])).unwrap();
        for rel in files.iter().skip(1) {
            let other = std::fs::read(root.join(rel)).unwrap();
            assert_eq!(first, other, "{} drifted from {}", rel, files[0]);
        }
    }
}

#[test]
fn tonic_readme_selects_stubs_explicitly() {
    let readme = include_str!("../protobuf-tonic/README.md");
    assert!(
        readme.contains("emit_tonic_stubs(true)"),
        "tonic README must select tonic stubs; default compile_protos is kernel"
    );
    assert!(
        readme.contains("prost::Message"),
        "tonic README must say these types are not prost::Message"
    );
}

#[test]
fn native_grpc_consumer_exercises_all_four_rpc_shapes() {
    let tmp = scratch("pbrs-onboarding-four-shapes");
    write_four_shapes_consumer(&tmp);
    let out = cargo_run(&tmp, None, true);
    assert!(out.status.success(), "consumer failed:\n{}", dump(&out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("[unary] hello ada"),
        "got stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("[client_streaming] hello grace, alan"),
        "got stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("[server_streaming] hello edsger #1, hello edsger #2, hello edsger #3"),
        "got stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("[bidi_streaming] hello barbara"),
        "got stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("[shutdown] clean shutdown complete"),
        "got stdout:\n{stdout}"
    );
}

#[test]
fn packaged_greeter_example_consumer_runs_all_four_shapes() {
    let tmp = scratch("pbrs-onboarding-packaged-greeter");
    write_packaged_greeter_consumer(&tmp, "pbrs-onboarding-packaged-greeter");
    let out = cargo_run(&tmp, None, true);
    assert!(
        out.status.success(),
        "packaged consumer failed:\n{}",
        dump(&out)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("[unary] hello ada"),
        "got stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("[client_streaming] hello grace, alan"),
        "got stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("[server_streaming] hello edsger #1, hello edsger #2, hello edsger #3"),
        "got stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("[bidi_streaming] hello barbara"),
        "got stdout:\n{stdout}"
    );
    assert!(
        stdout.contains("[shutdown] clean shutdown complete"),
        "got stdout:\n{stdout}"
    );
}

#[test]
fn packaged_production_recipe_exercises_tls_and_mtls_overload_and_drain() {
    let tmp = scratch("pbrs-onboarding-production");
    write_packaged_greeter_consumer(&tmp, "pbrs-onboarding-production-greeter");
    std::fs::write(tmp.join("src/main.rs"), PRODUCTION_CONSUMER_MAIN).unwrap();
    let fixtures = repo_root().join("pbrs-grpc/tests/tls_data");
    let server_key = std::fs::read_to_string(fixtures.join("server.key")).unwrap();
    let client_key = std::fs::read_to_string(fixtures.join("client.key")).unwrap();

    for mode in ["tls", "mtls"] {
        let out = cargo_run_with_args(&tmp, &[fixtures.as_os_str(), OsStr::new(mode)]);
        let output = dump(&out);
        assert!(
            !output.contains(&server_key)
                && !output.contains(&client_key)
                && !output.contains("-----BEGIN "),
            "local credential material must not appear in output"
        );
        assert!(out.status.success(), "consumer failed:\n{output}");
        let label = if mode == "tls" { "Tls" } else { "Mtls" };
        assert!(
            String::from_utf8_lossy(&out.stdout).contains(&format!(
                "[{label}] overload, readiness and bounded drain verified"
            )),
            "missing consumer proof:\n{output}"
        );
    }
    assert!(!tmp.join("server.key").exists());
    assert!(!tmp.join("client.key").exists());
    assert!(
        !std::fs::read_to_string(tmp.join("src/main.rs"))
            .unwrap()
            .contains("-----BEGIN "),
        "consumer must load fixtures by path, not embed credentials"
    );
}

#[test]
fn greeter_binary_production_recipe_runs_without_changing_default() {
    let root = repo_root();
    let guide = std::fs::read_to_string(root.join("docs/guides/production-service.md")).unwrap();
    let fixtures = root.join("pbrs-grpc/tests/tls_data");
    let server_key = std::fs::read_to_string(fixtures.join("server.key")).unwrap();
    let client_key = std::fs::read_to_string(fixtures.join("client.key")).unwrap();
    for (flag, mode) in [("--tls-demo", "Tls"), ("--mtls-demo", "Mtls")] {
        let command = format!(
            "cargo run --locked -p pbrs-grpc-example-greeter -- {flag} pbrs-grpc/tests/tls_data"
        );
        assert!(
            guide.contains(&command),
            "guide must run tested code: {command}"
        );
        let mut cmd = Command::new("cargo");
        cmd.args([
            "run",
            "--locked",
            "--offline",
            "-p",
            "pbrs-grpc-example-greeter",
            "--",
            flag,
            "pbrs-grpc/tests/tls_data",
        ])
        .current_dir(&root)
        .env(
            "CARGO_TARGET_DIR",
            root.join("target/integration-consumers"),
        )
        .env("CARGO_TERM_COLOR", "never");
        apply_cargo_home(&mut cmd);
        let out = cargo_output(&mut cmd, "run guide command");
        let output = dump(&out);
        assert!(
            !output.contains(&server_key)
                && !output.contains(&client_key)
                && !output.contains("-----BEGIN "),
            "local credential material must not appear in output"
        );
        assert!(out.status.success(), "binary failed:\n{output}");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains(&format!(
                "[{mode}] overload, readiness and bounded drain verified"
            )),
            "missing binary proof:\n{output}"
        );
    }
}

#[test]
fn greeter_example_binary_runs_and_prints_hello_world() {
    let greeter_dir = repo_root().join("examples").join("greeter");
    let out = cargo_run(&greeter_dir, None, true);
    assert!(
        out.status.success(),
        "greeter binary failed:\n{}",
        dump(&out)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.trim(), "hello world", "got stdout:\n{stdout}");
}

/// Files that a page shows whole, named by `file=<path>` on the fence.
#[derive(Default)]
struct PageFiles {
    /// The files a reader ends up with.
    after: std::collections::BTreeMap<String, String>,
    /// The files that the page's `diff` fences start from.
    before: std::collections::BTreeMap<String, String>,
    /// Partial code named by `recipe=<id>`, as one module for each.
    recipes: String,
}

/// Extract the named fences of a page. A `diff` fence holds a complete file, so
/// it yields the version before the change and the version after it.
fn page_files(page: &str) -> PageFiles {
    let text = std::fs::read_to_string(repo_root().join(page)).unwrap();
    let mut files = PageFiles::default();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(info) = line.strip_prefix("```") else {
            continue;
        };
        let body: Vec<&str> = lines.by_ref().take_while(|line| *line != "```").collect();
        let whole = |body: &[&str]| body.iter().map(|line| format!("{line}\n")).collect();
        let side = |change: char| {
            body.iter()
                .filter(|line| !line.starts_with(change))
                .map(|line| format!("{}\n", line.get(1..).unwrap_or_default()))
                .collect::<String>()
        };
        let mut words = info.split_whitespace();
        let lang = words.next().unwrap_or_default();
        match words.next().and_then(|name| name.split_once('=')) {
            Some(("file", path)) => {
                let (before, after) = if lang == "diff" {
                    (side('+'), side('-'))
                } else {
                    (whole(&body), whole(&body))
                };
                files.before.insert(path.to_owned(), before);
                let earlier = files.after.insert(path.to_owned(), after);
                assert!(earlier.is_none(), "{page} shows {path} twice");
            }
            Some(("recipe", id)) => {
                let code: String = whole(&body);
                files.recipes.push_str(&format!(
                    "#[allow(dead_code)]\nmod {id} {{\nuse super::*;\n{code}}}\n"
                ));
            }
            Some(other) => panic!("{page} has an unknown fence attribute: {other:?}"),
            None => {}
        }
    }
    files
}

/// Turn the page's dependency sections into a manifest that uses this checkout.
fn page_manifest(name: &str, sections: &str) -> String {
    let root = repo_root();
    let mut manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2024\"\n[workspace]\n"
    );
    for line in sections.lines() {
        let path = match line.split_once(" = \"").map(|(name, _)| name) {
            Some("pbrs") => Some(root.clone()),
            Some(name @ ("pbrs-grpc" | "protobuf-tonic" | "protobuf-tonic-build")) => {
                Some(root.join(name))
            }
            _ => None,
        };
        match (path, line.split_once(" = ")) {
            (Some(path), Some((name, _))) => {
                manifest.push_str(&format!("{name} = {{ path = \"{}\" }}\n", path.display()));
            }
            _ => manifest.push_str(&format!("{line}\n")),
        }
    }
    manifest
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// Write a page's files as a fresh crate, on a port that nothing else uses.
fn write_page_crate(
    name: &str,
    files: &std::collections::BTreeMap<String, String>,
    port: u16,
) -> PathBuf {
    let dir = scratch(name);
    for (path, content) in files {
        let content = if path == "Cargo.toml" {
            page_manifest(name, content)
        } else {
            content.replace("50051", &port.to_string())
        };
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    dir
}

fn assert_stdout(out: &Output, expected: &str) {
    assert!(out.status.success(), "page crate failed:\n{}", dump(out));
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
}

struct Server(std::process::Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Build a page's `server` and `client` binaries and start the server. The
/// binaries are copied because every page gives them the same names.
fn start_page_server(name: &str, page: &str) -> (Server, Command) {
    let port = free_port();
    let dir = write_page_crate(name, &page_files(page).after, port);
    let target = repo_root().join("target/integration-consumers");
    let mut build = Command::new("cargo");
    build
        .args(["build", "--offline", "--bins"])
        .current_dir(&dir)
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_TERM_COLOR", "never");
    apply_cargo_home(&mut build);
    let out = cargo_output(&mut build, "build page crate");
    assert!(out.status.success(), "{page} must build:\n{}", dump(&out));
    for bin in ["server", "client"] {
        std::fs::copy(target.join("debug").join(bin), dir.join(bin)).unwrap();
    }

    let mut server = Server(
        Command::new(dir.join("server"))
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    for _ in 0..200 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return (server, Command::new(dir.join("client")));
        }
        assert!(
            server.0.try_wait().unwrap().is_none(),
            "{page} server exited"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("{page} server never listened on port {port}");
}

#[test]
fn first_message_page_builds_and_runs() {
    let files = page_files("docs/guides/first-message.md");
    let dir = write_page_crate("pbrs-page-first-message", &files.after, 0);
    assert_stdout(&cargo_run(&dir, None, true), "Ada Lovelace\n");
}

#[test]
fn tonic_page_builds_and_runs_before_and_after_the_swap() {
    let mut files = page_files("docs/guides/tonic.md");
    // `keep/` marks the files of the choice that keeps the Prost messages.
    let mut keep = files.before.clone();
    for name in ["Cargo.toml", "build.rs"] {
        let marked = format!("keep/{name}");
        assert_eq!(
            files.before.remove(&marked).unwrap(),
            files.before[name],
            "both choices must start from the same {name}"
        );
        keep.remove(&marked);
        keep.insert(name.to_owned(), files.after.remove(&marked).unwrap());
    }
    let dir = write_page_crate("pbrs-page-tonic-before", &files.before, free_port());
    assert_stdout(
        &cargo_run(&dir, None, true),
        "A-1 ships to Lisbon\n2 x tea\nPending\nPaid\n",
    );

    // The application is the one from before, without a change.
    assert_eq!(keep["src/main.rs"], files.before["src/main.rs"]);
    assert!(!keep["Cargo.toml"].contains("tonic-prost"), "{keep:?}");
    let dir = write_page_crate("pbrs-page-tonic-keep", &keep, free_port());
    assert_stdout(
        &cargo_run(&dir, None, true),
        "A-1 ships to Lisbon\n2 x tea\nPending\nPaid\n",
    );

    // The conversion recipe needs a Prost type, as in a service that is half moved.
    let mut after = files.after;
    after
        .get_mut("Cargo.toml")
        .unwrap()
        .insert_str("[dependencies]\n".len(), "prost = \"0.14\"\n");
    let main = after.get_mut("src/main.rs").unwrap();
    main.push_str(&files.recipes);
    main.push_str(
        r#"
#[allow(dead_code)]
mod legacy {
    #[derive(Clone, PartialEq, ::prost::Message)]
    pub struct Address {
        #[prost(string, tag = "1")]
        pub city: ::prost::alloc::string::String,
    }
}
"#,
    );
    let dir = write_page_crate("pbrs-page-tonic-after", &after, free_port());
    assert_stdout(
        &cargo_run(&dir, None, true),
        "A-1 ships to Lisbon\n2 x tea\nState::Pending\nState::Paid\n",
    );
}

#[test]
fn service_pages_build_run_and_drain() {
    use std::io::{BufRead, Read};

    for (name, page) in [
        ("hello-tonic", "protobuf-tonic/README.md"),
        ("hello-grpc", "pbrs-grpc/README.md"),
    ] {
        let (_server, mut client) = start_page_server(name, page);
        assert_stdout(&client.output().unwrap(), "Hello, Ada!\n");
    }

    let page = "docs/guides/first-service.md";
    let (mut server, mut client) = start_page_server("hello-grpc", page);
    let mut client = client.stdout(std::process::Stdio::piped()).spawn().unwrap();
    let mut stdout = std::io::BufReader::new(client.stdout.take().unwrap());
    let mut printed = String::new();
    while !printed.contains("out of time\nHello #1, Ada!\n") {
        assert_ne!(stdout.read_line(&mut printed).unwrap(), 0, "{printed}");
    }
    // Press Ctrl-C in the server's terminal during the last stream.
    let interrupt = Command::new("kill")
        .args(["-INT", &server.0.id().to_string()])
        .status()
        .unwrap();
    assert!(interrupt.success());
    stdout.read_to_string(&mut printed).unwrap();
    assert!(client.wait().unwrap().success(), "{printed}");
    assert!(
        printed.starts_with("Hello, Ada!\nHello #1, Ada!\n"),
        "{printed}"
    );
    assert!(
        printed.ends_with(
            "out of time\nHello #1, Ada!\nHello #2, Ada!\nHello #3, Ada!\nHello #4, Ada!\nHello #5, Ada!\n"
        ),
        "{printed}"
    );
    assert!(server.0.wait().unwrap().success());
    let mut log = String::new();
    server
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut log)
        .unwrap();
    assert!(log.ends_with("drained\n"), "{log}");
}
