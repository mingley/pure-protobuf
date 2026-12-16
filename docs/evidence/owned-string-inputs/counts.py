"""Check bytes and ownership across generated setters and profile one call loop."""
import json
from hashlib import sha256
from pathlib import Path
import re
import subprocess
import sys

KINDS = ("owned", "boxed", "borrowed", "spare", "string")
LENGTHS = (0, 3, 26, 27, 80, 4096)
CASES = [(k, n) for k in KINDS for n in LENGTHS]
ARMS = ("base", "candidate")


def hashes(mode):
    return {a: sha256(Path(f"{a}.{mode}").read_bytes()).hexdigest() for a in ARMS}


def validate(arm, kind, n, values, batch):
    reuse = n > 26 and (kind == "string" or (kind in ("owned", "boxed") and arm == "candidate"))
    want = batch if n > 26 and not reuse else 0
    if values != [want, want * n, int(reuse)]:
        raise ValueError(f"allocation or reuse mismatch for {arm} {kind} {n}")


def capture(path):
    data = dict(time=hashes("time"), alloc=hashes("alloc"), rows=[])
    for kind, length in CASES:
        row = {}
        for arm in ARMS:
            args = [kind, str(length)]
            def measurements(lib):
                numbers = subprocess.check_output([f"./{arm}.alloc", lib, *args, "512", "1"], text=True)
                return list(map(int, numbers.split()))[2:]
            fields = measurements("pbrs")
            validate(arm, kind, length, fields, 512)
            peer = measurements("prost")
            assert peer[:2] == ([512, 512 * length] if kind == "borrowed" and length else [0, 0])
            counts = []
            for batch in (256, 512):
                name = f"{arm}.cg" if (kind, length, batch) == ("boxed", 80, 512) else "other.cg"
                cmd = ["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                       "--toggle-collect=*transfer_window*", "--compress-pos=no", "--compress-strings=no",
                       "--separate-callers=32", "--callgrind-out-file="+name,
                       f"./{arm}.time", "pbrs", *args, str(batch), "1"]
                subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL)
                profile = Path(name).read_text()
                total = int(re.search(r"^totals: (\d+)$", profile, re.M)[1])
                assert "transfer_window" in profile and f"summary: {total}\n" in profile and total > 0
                counts.append(total)
            row[arm] = [fields, peer[:2], counts]
        data["rows"].append([kind, length, row])
        print(kind, length, *[(x[-1][1]-x[-1][0])/256 for x in row.values()], flush=True)
    with path.open("x") as out:
        json.dump(data, out)
        out.write("\n")


if __name__ == "__main__":
    capture(Path(sys.argv[1]))
