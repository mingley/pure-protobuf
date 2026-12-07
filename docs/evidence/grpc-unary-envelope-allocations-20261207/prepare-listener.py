"""Create the private instrumented listener in a disposable source checkout."""

import argparse
from pathlib import Path
import shutil

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--tree", required=True, type=Path)
p.add_argument("--generated", required=True, type=Path)
args = p.parse_args()
packet = Path(__file__).resolve().parent
crate = args.tree / "pbrs-grpc"
src = crate / "allocator-probe"
manifest = crate / "Cargo.toml"
assert not src.exists() and "unary-map-listener" not in manifest.read_text()
generated = args.generated / "grpc/testing/test.pbrs_grpc.rs"
assert generated.exists()
shutil.copytree(crate / "src", src)
request = src / "request.rs"
source = request.read_text()
marker = "pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Request<U> {"
assert source.count(marker) == 1
start = source.index(marker) + len(marker)
end = source.index("\n    }", start)
source = (source[:start] + """
        let inbound = self.remote_addr().is_some();
        let before = crate::counters::snapshot();
        let mapped = {""" + source[start:end] + """
        };
        let after = crate::counters::snapshot();
        if inbound {
            crate::record_map(after.0-before.0, after.1-before.1);
        }
        mapped""" + source[end:])
request.write_text(source)
shutil.copyfile(args.tree / "rpc-bench/src/payload.rs", src / "probe_payload.rs")
shutil.copyfile(generated, src / "probe_stub.rs")
messages = (args.generated / "grpc.testing.rs").read_text()
assert "/// Generated client implementations." in messages
(src / "probe_message.rs").write_text(messages.split("/// Generated client implementations.", 1)[0])
counter = (packet / "map-count.rs").read_text().split("fn main()", 1)[0]
(src / "main.rs").write_text((src / "lib.rs").read_text() + counter + (packet / "tcp-listener.rs").read_text())
with manifest.open("a") as f:
    f.write('\n[[bin]]\nname = "unary-map-listener"\npath = "allocator-probe/main.rs"\n')
