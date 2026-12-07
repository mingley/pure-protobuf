"""Build a standalone retry peer against the pbrs-grpc checkout in the current directory."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib


def packages(lockfile):
    with lockfile.open("rb") as handle:
        return tomllib.load(handle)["package"]


def registry_versions(entries):
    return {
        (entry["name"], entry["version"], entry["source"], entry.get("checksum"))
        for entry in entries if "source" in entry
    }


def build(source, output):
    repo = Path.cwd()
    workspace_lock = repo / "Cargo.lock"
    workspace_packages = packages(workspace_lock)
    tokio, = (entry["version"] for entry in workspace_packages if entry["name"] == "tokio")
    with tempfile.TemporaryDirectory(prefix="pbrs-a6-peer-") as scratch:
        project = Path(scratch)
        (project / "src").mkdir()
        shutil.copyfile(source, project / "src/main.rs")
        (project / "Cargo.toml").write_text(
            '[workspace]\n[package]\nname = "a6-peer"\nversion = "0.0.0"\nedition = "2024"\n'
            '[dependencies]\n'
            f'pbrs-grpc = {{ path = {json.dumps(str(repo / "pbrs-grpc"))} }}\n'
            f'tokio = {{ version = "={tokio}", features = ["rt"] }}\n'
        )
        consumer_lock = project / "Cargo.lock"
        shutil.copyfile(workspace_lock, consumer_lock)
        # Cargo prunes the workspace lock for this consumer and adds its root package.
        subprocess.run(["cargo", "tree", "--depth=0"], cwd=project, stdout=subprocess.DEVNULL, check=True)
        unexpected = registry_versions(packages(consumer_lock)) - registry_versions(workspace_packages)
        if unexpected:
            raise ValueError(f"consumer resolved outside the workspace lock: {sorted(unexpected)}")
        records = subprocess.check_output(
            ["cargo", "build", "--locked", "--message-format=json-render-diagnostics"],
            cwd=project, text=True,
        )
        executable, = (
            artifact["executable"] for artifact in map(json.loads, records.splitlines())
            if artifact["reason"] == "compiler-artifact"
            and artifact["target"]["name"] == "a6-peer" and artifact["executable"]
        )
        shutil.copy2(executable, output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--source", type=Path, default=Path(__file__).with_name("native.rs"))
    args = parser.parse_args()
    build(args.source.resolve(), args.output.resolve())
