"""Create the instrumented RX-10j server in a private source tree."""
import io
from pathlib import Path
from runpy import run_path
import subprocess
import sys
import tarfile
import tomllib

PIN = "ee944ee9643b57af38020c7d9d5afebb8cc7d3cf"
HERE = Path(__file__).resolve().parent
TOOLS = run_path("docs/evidence/rx-10h/prepare.py")
edit, append, metadata = [TOOLS[k] for k in ("edit", "append", "metadata")]


def instrument(tokio, src):
    coop = tokio / "src/task/coop"
    append(coop / "mod.rs", "#[doc(hidden)]\npub mod rx14;")
    (coop / "rx14.rs").write_bytes((HERE / "counters.rs").read_bytes())
    # A readiness grant consumes a unit even if the subsequent syscall
    # returns WouldBlock. A registered wait restores the provisional unit.
    reg = tokio / "src/runtime/io/registration.rs"
    edit(reg, "let ev = ready!(self.shared.poll_readiness(cx, direction));", """
        let polled = self.shared.poll_readiness(cx, direction);
        if polled.is_pending() {
            crate::task::coop::rx14::io(matches!(direction, Direction::Write), false);
        }
        let ev = ready!(polled);""")
    edit(reg, "coop.made_progress();\n        Poll::Ready(Ok(ev))",
         """coop.made_progress();
        crate::task::coop::rx14::io(matches!(direction, Direction::Write), true);
        Poll::Ready(Ok(ev))""")
    chan = tokio / "src/sync/mpsc/chan.rs"
    body = chan.read_text().split("    pub(crate) fn recv_many(", 1)[1].split(
        "    /// Try to receive the next value.", 1)[0]
    if body.count("coop.made_progress();") != 4:
        raise ValueError("unexpected recv_many")
    edit(chan, body, body.replace("coop.made_progress();", """coop.made_progress();
        crate::task::coop::rx14::receive(buffer.len() - initial_length);""").replace(
        "let initial_length = buffer.len();", "").replace(
        "if limit == 0 {", "let initial_length = buffer.len();\n        if limit == 0 {"))
    owner = src / "server/coalesced.rs"
    mark = "        let mut this = self.project();"
    edit(owner, mark, "        let _outer = tokio::task::coop::rx14::enter();\n" + mark)
    mark = "let before = self.flags.fetch_or(NOTIFIED, Ordering::AcqRel);"
    edit(owner, mark, mark + "\n        tokio::task::coop::rx14::wake(before & POLLING != 0);")
    handler = src / "server/drain.rs"
    edit(handler, "tokio::pin!(handler);\n    tokio::select! {", """tokio::pin!(handler);
    tokio::task::coop::rx14::handler();
    tokio::select! {""")
    stream = src / "stream.rs"
    mark = "if let Poll::Ready(n) = std::pin::pin!(rx.recv_many(out, limit)).poll(&mut noop_cx) {"
    edit(stream, mark, mark + "\n            tokio::task::coop::rx14::immediate(n);")
    edit(stream, "\n        taken\n    }", """
        tokio::task::coop::rx14::fallback(taken);
        taken
    }""")


def setup(root):
    root.mkdir()
    tree = subprocess.check_output(["git", "archive", PIN, *TOOLS["SOURCES"]])
    with tarfile.open(fileobj=io.BytesIO(tree)) as archive:
        archive.extractall(root, filter="data")
    bench = root / "rpc-bench/Cargo.toml"
    lock = tomllib.loads(bench.with_name("Cargo.lock").read_text())["package"]
    meta = metadata(root, "--locked")
    item, = (p for p in lock if p["name"] == "tokio")
    tokio = TOOLS["registry"](meta, root, "tokio", item["version"], item["checksum"])
    append(bench, f'[patch.crates-io]\ntokio.path = "../{tokio.name}"')
    instrument(tokio, root / "pbrs-grpc/src")
    edit(root / "rpc-bench/src/main.rs", "async fn main() {", """async fn main() {
    tokio::task::coop::rx14::start(std::env::var("RX_COUNT").unwrap().parse().unwrap());
    let mut signal = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1()).unwrap();
    drop(tokio::spawn(async move {
        signal.recv().await.unwrap();
        tokio::task::coop::rx14::snapshot();
    }));""")
    after = metadata(root)
    def packages(doc):
        return sorted((p["name"], p["version"]) for p in doc["packages"])
    if packages(meta) != packages(after):
        raise ValueError("package versions changed")
    pkg, = (p for p in after["packages"] if p["name"] == "tokio")
    if Path(pkg["manifest_path"]) != tokio / "Cargo.toml":
        raise ValueError("wrong Tokio build")


if __name__ == "__main__":
    setup(Path(sys.argv[1]).resolve())
