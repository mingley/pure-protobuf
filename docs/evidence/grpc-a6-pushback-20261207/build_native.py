"""Link the public client against the libraries selected by the locked policy_retry test."""
import json
from pathlib import Path
import subprocess
import sys

output = Path(sys.argv[1]).resolve()
source = Path(__file__).with_name("native.rs")
result = subprocess.check_output([
    "cargo", "test", "--locked", "-p", "pbrs-grpc", "--test", "policy_retry",
    "--no-run", "--message-format=json"], text=True)
artifacts = {}
search = set()
for line in result.splitlines():
    entry = json.loads(line)
    if entry["reason"] == "compiler-artifact":
        for filename in entry["filenames"]:
            path = Path(filename)
            search.add(str(path.parent))
            if path.suffix == ".rlib":
                artifacts[entry["target"]["name"]] = filename
    if entry["reason"] == "build-script-executed":
        search.update(entry.get("linked_paths", []))
command = ["rustc", "--edition=2024", str(source), "-o", str(output)]
for directory in sorted(search):
    command.extend(["-L", directory])
for name in ("pbrs_grpc", "tokio"):
    command.extend(["--extern", f"{name}={artifacts[name]}"])
subprocess.run(command, check=True)
