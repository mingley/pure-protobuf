"""Count calls to the bulk decoder in the split-field timing binaries."""
import hashlib
import json
from pathlib import Path
import re
from subprocess import check_output
from tempfile import TemporaryDirectory


def trace(binary, layout, count):
    with TemporaryDirectory() as temp:
        path = Path(temp) / "trace"
        check_output(["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                      "--toggle-collect=packed_window", "--compress-strings=no", "--separate-callers=32",
                      "--callgrind-out-file=" + str(path),
                      binary, "pbrs", layout, str(count), "1000"])
        raw = path.read_text()
    total = int(re.search(r"^totals: (\d+)$", raw, re.M)[1])
    if not total or f"summary: {total}\n" not in raw or "packed_window" not in raw:
        raise ValueError("incomplete profile")
    calls = re.findall(r"^cfn=pbrs::wire::bulk_decode_varints.*packed_window.*\ncalls=(\d+)", raw, re.M)
    return {"ir": total, "calls": sum(map(int, calls))}


def main():
    results = {}
    for filename in ("segments/base.time", "segments/trial.time", "direct/segments/trial.time"):
        binary = Path(filename)
        results[filename] = {
            "sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
            "cases": {layout + str(n): trace(binary, layout, n)
                      for layout in ("readsingle", "readsplit", "readeight") for n in (16, 256)},
        }
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
