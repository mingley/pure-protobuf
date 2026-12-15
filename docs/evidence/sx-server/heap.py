"""Inspect the separate heap profiles. No profiler timings enter the score."""
import gzip
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def totals(path):
    data = json.loads(gzip.decompress(path.read_bytes()))
    for point in data["pps"]:
        stack = [data["ftbl"][i] for i in point["fs"]]
        if "SegSink>::reserve_new" in stack[0]:
            yield "frame", point["tbk"], point["tb"]
        if "BytesMut>::reserve_inner" in stack[0] and "Connection" in stack[1]:
            yield "connection", point["tbk"], point["tb"]
        if any("ProstDecoder" in f for f in stack) and point["tbk"] > 100:
            yield "Prost decoder", point["tbk"], point["tb"]


source = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE
for width in [53, 54, 55]:
    if not (source / f"pbrs-{width}.dhat.gz").is_file():
        raise ValueError(f"missing profile for {width} bytes")
for path in sorted(source.glob("*.dhat.gz")):
    print(path.name, list(totals(path)))

if len(sys.argv) > 1:
    sys.exit(0)

groups = {}
for line in (HERE / "sizes.jsonl").read_text().splitlines():
    row = json.loads(line)
    sample = row["sample"]
    if sample["errors"] or not sample["calls"] or sample["pass"] != "alloc":
        raise ValueError("invalid control")
    key = row["protobuf_bytes"], row["string_bytes"], sample["impl"]
    groups.setdefault(key, []).append(sample["alloc_bytes_per_call"])
for (size, text, peer), amounts in sorted(groups.items()):
    print(f"{size} bytes, {text} string bytes, {peer} requested {amounts}")
