"""Compare DHAT allocation sites in the four separate unary profiles."""
import gzip
import json
from pathlib import Path
import sys


def summarize(path):
    data = json.loads(gzip.decompress(path.read_bytes()))
    frames = replies = clones = boxes = 0
    for point in data["pps"]:
        stack = [data["ftbl"][i] for i in point["fs"]]
        n = point["tbk"]
        if "SegSink>::reserve_new" in stack[0]:
            if point["tb"] != 59 * n:
                raise ValueError("expected one 59-byte frame per call")
            frames += n
        if "frame_reader::metadata_from_response" in stack[0]:
            replies += n
        if "HeaderMap as core::clone::Clone>::clone" in stack[0] and "grpc_request_miss" in stack[1]:
            clones += n
        if "Headers>::post_request_boxed_miss" in stack[0]:
            boxes += n
    if not frames or frames != replies:
        raise ValueError("request and response counts differ or symbols changed")
    return frames, clones, boxes


def main(root):
    rows = list(map(json.loads, (root / "profile.jsonl").read_text().splitlines()))
    cases = [(1, 1), (1, 8), (16, 1), (16, 8)]
    print("| Connections × depth | Frames | Map allocations | Header boxes | Combined per frame |")
    print("|---|---:|---:|---:|---:|")
    for (conns, depth), row in zip(cases, rows, strict=True):
        required = {
            "client": "pbrs", "impl": "tonic", "kind": "unary", "transport": "h2c",
            "conns": conns, "depth": depth, "in_flight": conns * depth, "errors": 0,
        }
        if any(row[k] != v for k, v in required.items()):
            raise ValueError("invalid profile control")
        path = root / f"{conns}x{depth}.dhat.gz"
        frames, clones, boxes = summarize(path)
        if not 0 < row["calls"] <= frames:
            raise ValueError("inconsistent timed and profiled counts")
        print(f"| {conns} × {depth} | {frames:,} | {clones:,} | {boxes:,} | {(clones + boxes) / frames:.3f} |")


if __name__ == "__main__":
    main(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent)
