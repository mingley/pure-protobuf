"""RX-10d. Compare producer strategies with the same binary for both servers."""

import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "grpc-client-four-reply-20261211"))
import report
import screen


def schedule():
    # Every combination visits every slot once. Reverse both pairs in alternate blocks.
    for mode in report.MODES:
        for block, order in enumerate(("ABCD", "DCBA", "CDAB", "BADC"), 1):
            for cell in order:
                role = "native" if cell in "AB" else "tonic"
                yield role, block, 8000, 4096, 0, mode, cell in "BD"
    for role in screen.ROLES:
        yield role, 1, 200, 128, 10, "timing", True


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def pins(directory):
    return {name: digest(directory / name) for name in ("base", "server", *report.HOOKS)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    if not __debug__ or any(k in os.environ for k in ("LD_PRELOAD", "RPC_WINDOW_ALLOCS", "PBRS_INLINE")):
        parser.error("use normal Python with no injected hooks or producer setting")
    cores = [screen.CLIENT_CPU, screen.SERVER_CPU]
    allowed = sorted(os.sched_getaffinity(0))
    if not set(cores) <= set(allowed):
        parser.error("CPUs 1 and 4 required")
    args.hooks = args.build.resolve()
    args.server, args.client, args.vary = args.hooks / "server", args.hooks / "base", "server"
    doc = dict(binaries=pins(args.hooks), driver=digest(Path(screen.__file__)),
               producer_patch=digest(HERE / "producer.patch"), capture=digest(Path(__file__)),
               workers=screen.WORKERS, cores=cores, allowed=allowed, system=platform.platform(),
               quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
               topology={i: [Path(f"/sys/devices/system/cpu/cpu{i}/topology/{k}").read_text().strip()
                             for k in ("physical_package_id", "core_id", "thread_siblings_list")]
                         for i in cores}, cells=[])
    for *job, inline in schedule():
        if inline:
            os.environ["PBRS_INLINE"] = "1"
        else:
            os.environ.pop("PBRS_INLINE", None)
        with tempfile.TemporaryDirectory() as tmp:
            row = screen.capture(args, *job, Path(tmp))
        assert row["server_ready"]["inline_enabled"] == str(inline).lower()
        doc["cells"].append(row)
        print(*job, inline, row["metrics"]["successful_rpcs"], flush=True)
    with args.output.open("xb") as output:
        output.write(gzip.compress(json.dumps(doc, separators=(",", ":")).encode(), mtime=0))


if __name__ == "__main__":
    main()
