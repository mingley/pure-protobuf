"""Prepare a native-only generated Prost listener inside a disposable source checkout."""

import argparse
from pathlib import Path
import shutil

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--tree", required=True, type=Path)
p.add_argument("--generated", required=True, type=Path)
args = p.parse_args()
crate = args.tree / "pbrs-grpc"
manifest = crate / "Cargo.toml"
src = crate / "dispatch-probe"
assert not src.exists() and "dispatch-probe-listener" not in manifest.read_text()
shutil.copytree(crate / "src", src)
bench = args.tree / "rpc-bench/src"
shutil.copyfile(bench / "payload.rs", src / "diag_payload.rs")
messages = (args.generated / "grpc.testing.rs").read_text()
assert "/// Generated client implementations." in messages
(src / "diag_messages.rs").write_text(messages.split("/// Generated client implementations.", 1)[0])
shutil.copyfile(args.generated / "grpc/testing/test.pbrs_grpc.rs", src / "diag_stub.rs")
benchmark = (bench / "main.rs").read_text()
handlers = (bench / "native_prost.rs").read_text()

def function(text, signature):
    return text[text.index(signature):].split("\n}", 1)[0] + "\n}\n"

start = handlers.index("impl native_prost_gen::TestService for Interop")
end = handlers.index("    async fn streaming_input_call(", start)
source = (src / "lib.rs").read_text() + """
pub const LOAD_MAX_PAYLOAD_BYTES: usize = 64 * 1024 * 1024;
#[path="diag_payload.rs"] mod payload;
mod prost_gen { include!("diag_messages.rs"); }
mod native_prost_gen { pub use crate::prost_gen::*; include!("diag_stub.rs"); }
type Duration = std::time::Duration;
""" + function(benchmark, "fn prost_payload_body(") + function(benchmark, "async fn prost_stream_reply(") + """
mod app {
    use super::{Request, Response, Status, native_prost_gen, prost_gen, prost_payload_body, payload, Duration};
    use super::codec::prost::Streaming;
    pub struct Interop { pub reply_gap: Duration, pub response_channel_depth: usize }
""" + handlers[start:end] + "\n}\n}\n" + """
#[tokio::main(worker_threads=2)]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let val = |key: &str, default: &str| args.iter()
        .find_map(|s| s.strip_prefix(key)).unwrap_or(default).parse::<usize>().unwrap();
    let size = val("--resp-bytes=", "1009");
    let gap = val("--reply-gap-ms=", "0");
    payload::configure(payload::Pattern::Noise, 7, 1024, size).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    println!("READY addr={}", listener.local_addr().unwrap());
    Router::new().add_service(native_prost_gen::TestServiceServer::new(app::Interop {
        reply_gap: Duration::from_millis(gap as u64), response_channel_depth: 8
    })).serve_listener(listener).await.unwrap();
}
"""
(src / "main.rs").write_text(source)
with manifest.open("a") as f:
    f.write('\n[[bin]]\nname = "dispatch-probe-listener"\npath = "dispatch-probe/main.rs"\n')
