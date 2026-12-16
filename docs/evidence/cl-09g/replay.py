"""Replay the minimal response probe and DHAT allocation evidence without network access."""
from collections import Counter
from pathlib import Path
import gzip
import json
import sys
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
PINNED = {
    "server-go": "896f560944a14f97afab61cc7856678cd9df2a2ccc187f92f62eecae19cd221d",
    "client-pbrs": "c9b992929a90e593bf529bc29d88acaf44f40207114cb045b7800073da7d7ec1",
    "small.pb": "7afe579f96243b80a5f411a9664b4aca14a8e77252dbb7035794d4ec14174efa",
}
# Warmup seconds, post-warmup calls, lifetime frames, map allocations and bytes.
SAVED = {"h2c": (3, 545, 2164, 8652, 813288), "tls": (12, 648, 6631, 26520, 2492880)}


def check(ok, message):
    if not ok:
        raise ValueError(message)


def validate_shapes(path):
    counts = Counter()
    for line in path.read_text().splitlines():
        row = json.loads(line)
        address = urlsplit(row["url"])
        check(address.hostname == "127.0.0.1" and address.port, "expected loopback")
        check(row["verified_bytes"] == 54, "payload differs")
        check(row["head"] == {":status": 200, "content-type": "application/grpc"}, "header shape")
        check(row["tail"] == {"grpc-status": "0", "grpc-message": ""}, "trailer shape")
        counts[address.scheme] += 1
    check(counts == {"http": 3, "https": 3}, "expected three observations per transport")


def profile(directory, mode, archived):
    report = json.loads((directory / f"{mode}.json").read_text())
    expected = dict(client="pbrs", impl="go", kind="unary", transport=mode, load="pingpong",
                    threads=1, conns=1, depth=1, in_flight=1, errors=0, framed_bytes_per_direction=59,
                    payload_bytes=54, rep="1", cores="1")
    check(all(report[k] == value for k, value in expected.items()), "unmatched profile")
    data = json.loads(gzip.decompress((directory / f"{mode}.dhat.gz").read_bytes()))
    check(data["mode"] == "heap" and data["pps"], "empty DHAT profile")
    command = data["cmd"]
    for flag in ("--driver pbrs", "--kind unary", "--seconds 1", "--conns 1", "--depth 1",
                 "--threads 1", f"--warmup {report['warmup']:g}", "--tag impl=go",
                 f"--tag transport={mode}", f"--tag start={report['start']}"):
        check(f" {flag} " in f" {command} ", f"DHAT command mismatch for {flag}")
    check(("--tls-ca " in command) == (mode == "tls"), "wrong transport")
    counts = Counter()
    for point in data["pps"]:
        stack = [data["ftbl"][i] for i in point["fs"]]
        blocks, size = point["tbk"], point["tb"]
        counts["total_allocs"] += blocks
        counts["total_bytes"] += size
        if "recv_headers_general" in stack[0] and size == 176 * blocks:
            counts["general_receive"] += blocks
        if "driver::Client>::drive" in stack[0] and size == 5176 * blocks:
            counts["driver"] += blocks
        if "SegSink>::reserve_new" in stack[0]:
            check(size == 59 * blocks, "unexpected frame size")
            counts["frames"] += blocks
        for site in ("metadata_from_response", "metadata_from_trailers"):
            if f"frame_reader::{site}" in stack[0]:
                check(size == 48 * blocks, "metadata box size changed")
                counts[site] += blocks
        if ("HeaderMap as core::clone::Clone>::clone" in stack[0] and len(stack) > 1
                and "HeaderBlock>::load" in stack[1]):
            counts["map_allocs"] += blocks
            counts["map_bytes"] += size
    n = counts["frames"]
    check(n >= report["calls"] > 0, "missing frames or completions")
    if archived:
        values = (report["warmup"], report["calls"], n, counts["map_allocs"], counts["map_bytes"])
        check(values == SAVED[mode], "archived profile mismatch")
        check(n == counts["metadata_from_response"] == counts["metadata_from_trailers"],
              "metadata count disagrees with frames")
    print(mode, "measured calls", report["calls"], "lifetime counts", dict(counts))
    return counts


def main(directory):
    inputs = {key: digest for digest, key in
              (line.split() for line in (directory / "inputs.sha256").read_text().splitlines())}
    archived = directory.resolve() == HERE
    check(set(inputs) == set(PINNED) and inputs["small.pb"] == PINNED["small.pb"], "input mismatch")
    if archived:
        check(inputs == PINNED, "binary mismatch")
    else:
        print("Fresh profile inputs", inputs)
    validate_shapes(directory / "shape.jsonl")
    for mode in SAVED:
        profile(directory, mode, archived)


if __name__ == "__main__":
    main(Path(sys.argv[1]) if len(sys.argv) > 1 else HERE)
