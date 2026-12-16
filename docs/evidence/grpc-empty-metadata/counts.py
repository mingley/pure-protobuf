"""Count only the public API loop. Build allocations and instructions separately."""
from hashlib import sha256
from pathlib import Path
import json
import re
import subprocess
import sys

OPERATIONS = ("new", "clone", "request", "response", "copy_edit",
              "insert", "empty_get", "is_empty", "present", "get", "binary", "copy_get", "set",
              "mixed", "reserved")


def digest(path):
    return sha256(Path(path).read_bytes()).hexdigest()


def measure(arm):
    result = dict(arm=arm, time=digest(arm+".time"), alloc=digest(arm+".alloc"), rows={})
    for op in OPERATIONS:
        alloc, size, _, _, md, response = map(int, subprocess.check_output(
            ["./"+arm+".alloc", op, "1000"], text=True).split())
        counts = []
        for n in (1000, 2000):
            profile = Path(arm+".cg" if op == "clone" and n == 1000 else "last.cg")
            args = ["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                    "--toggle-collect=*metadata_window*", "--compress-pos=no", "--compress-strings=no",
                    "--separate-callers=32", "--callgrind-out-file=" + str(profile),
                    "./"+arm+".time", op, str(n), "profile"]
            subprocess.run(args, check=True, stdout=subprocess.DEVNULL)
            data = profile.read_text()
            total = int(re.search(r"^totals: (\d+)$", data, re.M)[1])
            if not total or f"summary: {total}\n" not in data or "metadata_window" not in data:
                raise ValueError("missing measurement loop")
            counts.append(total)
        result["rows"][op] = dict(requests=alloc, bytes=size, instructions=counts,
                                  metadata=md, response=response)
        print(op, alloc/1000, size/1000, (counts[1]-counts[0])/1000, flush=True)
    with open(arm+".json", "x") as out:
        json.dump(result, out, indent=2)
        out.write("\n")


if __name__ == "__main__":
    measure(sys.argv[1])
