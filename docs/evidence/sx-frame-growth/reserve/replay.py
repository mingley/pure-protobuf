"""RX-13. Rebuild the isolated decoder without touching the workspace."""
import argparse
import csv
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
OLD = "src.reserve(needed.max(target));"
TRIALS = {
    "base": OLD,
    "need": "src.reserve(needed);",
    "fit": "if !src.try_reclaim(needed) { " + OLD + " }",
    "spare": "if !src.try_reclaim(needed.saturating_add(1)) { " + OLD + " }",
}
HEADER = ["arm", "width", "offset", "split", "held", "frames"]
SITES = ["next", "next_B", "short", "short_B", "handoff", "handoff_B", "moved_B", "reads"]
# Width includes the 9-byte HTTP/2 header.
PROFILES = [(67, 0, 1), (68, 0, 1), (69, 0, 1), (68, 0, 8),
            (68, 3, 1), (68, 3, 8), (16393, 0, 1), (65545, 0, 1)]


def cases():
    for width in (64, 67, 68, 69, 128, 16393, 65545):
        for offset, split, held in ((0, 0, 0), (0, 0, 1), (0, 0, 8), (0, 3, 1),
                                    (0, 3, 8), (133, 0, 1)):
            yield width, offset, split, held, 30000 if width < 256 else 128


def check_archives():
    for name, full, partial in (("sx-frame-growth/baseline-54", 6, 6),
                                ("sx-server/pbrs-54", 8, 7)):
        with gzip.open(HERE.parents[1] / f"{name}.dhat.gz") as f:
            data = json.load(f)
        stack, = [p for p in data["pps"] if p["tb"] > 50000 and any(
            "reserve_inner" in data["ftbl"][i] for i in p["fs"])]
        assert stack["tb"] == full * 65536 + partial * 135116
        assert stack["tbk"] == full + partial
        assert (stack["mb"], stack["mbk"]) == (65536 + 135116, 2)


def build_inputs(path, lock):
    package, = [p for p in tomllib.loads(lock.read_text())["package"] if p["name"] == "bytes"]
    home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    name = "bytes-" + package["version"]
    crate = next((home / "registry/cache").glob(f"*/{name}.crate"))
    assert hashlib.sha256(crate.read_bytes()).hexdigest() == package["checksum"]
    with tarfile.open(crate) as tar:
        tar.extractall(path, filter="data")
    subprocess.run(["rustc", "--crate-name", "bytes", "--crate-type=rlib", "--edition=2021",
                    "--cfg", 'feature="std"', "-O", f"{name}/src/lib.rs"], cwd=path, check=True)

    codec = ROOT / "pbrs-grpc/src/h2_backend"
    src = (codec / "codec/framed_read.rs").read_text()
    assert "pub const HEADER_LEN: usize = 9;" in (codec / "frame/mod.rs").read_text()
    capacity, = re.findall(r"^const INITIAL_READ_BUFFER_CAPACITY:.*$", src, re.M)
    decoder = capacity + "\n" + src[src.index("struct H2FrameDecoder {"):src.index("// ===== impl Continuable")]
    assert decoder.count(OLD) == 1
    meter = (HERE.parents[1] / "reflection-person-20261207/parse-cost/alloc_counts.rs").read_text()
    (path / "meter.rs").write_text(meter[meter.index("use std::alloc"):meter.index("pub fn measure(")])
    tests = (HERE.parent / "ownership.rs").read_text()
    tests = tests.replace("use tokio_util::codec::Decoder;", "use super::Decoder;")
    (path / "probe.rs").write_text((HERE / "probe.rs").read_text() + tests)
    return decoder


def rebuild(path, lock, profile):
    def run(*args):
        return subprocess.check_output(list(map(str, args)), cwd=path, text=True).strip()

    decoder = build_inputs(path, lock)
    counts, instructions = [], []
    for arm, new in TRIALS.items():
        text = decoder.replace(OLD, new)
        if arm == "need":
            text = text.replace("let target = INITIAL_READ_BUFFER_CAPACITY.saturating_sub(src.len());", "")
        (path / "decoder.rs").write_text(text)
        cmd = ["rustc", "-O", "--edition=2021", "--extern", "bytes=libbytes.rlib", "probe.rs"]
        run(*cmd, "--test", "-o", "control")
        assert "4 passed" in run("./control", "--test-threads=1")
        run(*cmd, "--cfg", "meter")
        if arm == "base":
            for n, want in [(1023, [0, 0, 0, 0]), (1024, [1, 65536, 0, 0]),
                            (1987, [1, 65536, 0, 0]), (1988, [1, 65536, 1, 135116])]:
                assert list(map(int, run("./probe", 68, 0, 0, 1, n).split(",")))[:4] == want
        for case in cases():
            row = list(map(int, run("./probe", *case).split(",")))
            counts.append([arm, *case, *row])
        if not profile or arm not in ("base", "spare"):
            continue
        run(*cmd)
        for width, split, held in PROFILES:
            case = width, 0, split, held, 30000 if width < 256 else 128
            run("valgrind", "-q", "--tool=callgrind", "--collect-atstart=no", "--toggle-collect=replay",
                "--callgrind-out-file=out.cg", "./probe", *case)
            report = (path / "out.cg").read_text()
            total, = re.findall(r"^totals: (\d+)$", report, re.M)
            assert "events: Ir\n" in report and int(total) > 0
            instructions.append([arm, *case, int(total)])
    return counts, instructions


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--profile", action="store_true")
    parser.add_argument("--workspace-lock", action="store_true")
    args = parser.parse_args()
    lock = ROOT / ("Cargo.lock" if args.workspace_lock else "bench/sx/server/Cargo.lock")
    check_archives()
    args.output.mkdir(exist_ok=False)
    with tempfile.TemporaryDirectory(dir=args.output) as scratch:
        counts, profiles = rebuild(Path(scratch), lock, args.profile)
    for name, rows, labels in [("counts", counts, SITES), ("instructions", profiles, ["Ir"])]:
        if rows:
            with (args.output / (name + ".csv")).open("w", newline="") as f:
                writer = csv.writer(f, lineterminator="\n")
                writer.writerow(HEADER + labels)
                writer.writerows(rows)
            print(f"{name}: {len(rows)} cases")


if __name__ == "__main__":
    main()
