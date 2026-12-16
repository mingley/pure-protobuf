"""Emit the RX-10v benchmark patch from the unmodified 5b2f316 source tree.

Run at the repository root. Apply the output with patch -p1 --fuzz=0
in a scratch copy. The production library and client settings stay fixed.
"""
from difflib import unified_diff
from hashlib import sha256
from pathlib import Path
import sys


def pinned(name, digest):
    data = Path(name).read_bytes()
    if sha256(data).hexdigest() != digest:
        raise SystemExit(f"RX-10v requires {name} from 5b2f316")
    return data.decode()


def main():
    pinned("rpc-bench/Cargo.lock", "1b13241d594059a6da5ba4263cb3b4d2d34a3e21db108848ebb2796e0cdd1b70")
    name = "rpc-bench/src/main.rs"
    src = pinned(name, "77dc0d8483e41a809b9025448613d50feebade98fabc3f7496e2ab45ac8e2517")
    edited = src.replace(
        "async fn run_load_server(args: &[String], opts: LoadCliArgs) -> Result<(), String> {",
        """async fn run_load_server(
    args: &[String],
    opts: LoadCliArgs,
    event_interval: u32,
) -> Result<(), String> {""",
    ).replace(
        'payload_response_bytes={}{pacing}{depth}",',
        'payload_response_bytes={}{pacing}{depth} event_interval={event_interval}",',
    ).replace(
        "#[tokio::main]\nasync fn main() {",
        """fn main() {
    // RX-10v only. Match #[tokio::main] and leave the control at Tokio 1.53.1's default.
    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    let mut event_interval = 61;
    if let Some(value) = std::env::var_os("PBRS_RX10V_EVENT_INTERVAL") {
        if std::env::args().nth(1).as_deref() != Some("load-server") || value != "16" {
            eprintln!("PBRS_RX10V_EVENT_INTERVAL must be unset or 16 on load-server only");
            std::process::exit(2);
        }
        event_interval = 16;
        runtime.event_interval(event_interval);
    }
    runtime
        .enable_all()
        .build()
        .expect("Failed building the Runtime")
        .block_on(benchmark_main(event_interval));
}

async fn benchmark_main(event_interval: u32) {""",
    ).replace(
        "let serve = run_load_server(&args, load_opts);",
        "let serve = run_load_server(&args, load_opts, event_interval);",
    )
    sys.stdout.writelines(unified_diff(src.splitlines(True), edited.splitlines(True),
                                      "a/" + name, "b/" + name))


if __name__ == "__main__":
    main()
