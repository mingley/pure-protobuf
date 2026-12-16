"""Count work inside the same Rust and C fresh-parse windows across lengths."""
from itertools import product
import json
from pathlib import Path
import re
import subprocess
import sys

work = Path(sys.argv[1])
for arm, length in product(("base", "fast", "upb"), (1, 8, 16, 256, 2048)):
    name = f"f3-{length}"
    data = work / "data" / name
    path = work / f"{arm}-{name}.cg"
    if arm == "upb":
        command = [work / "peer", work / "desc", data, "1"]
        calls = 272  # 16 warmups and 256 measured operations
    else:
        command = [work / arm / "time", data, "read", "8", "profile"]
        calls = 8
    subprocess.run(["valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
                    "--toggle-collect=*record_window*", "--compress-pos=no", "--compress-strings=no",
                    "--separate-callers=32", f"--callgrind-out-file={path}", *command],
                   check=True, stdout=subprocess.DEVNULL)
    text = path.read_text()
    total = int(re.search(r"^summary: (\d+)", text, re.M)[1])
    fixed = 0
    in_fixed = False
    edge = False
    for line in text.splitlines():
        if line.startswith("fn="):
            in_fixed = "decode::append_fixed::<8" in line
        elif line.startswith("calls="):
            edge = True
        elif line[:1].isdigit():
            if in_fixed and not edge:
                fixed += int(line.split()[-1])
            edge = False
    if total <= 0 or (arm != "upb" and not 0 < fixed <= total):
        raise ValueError((name, arm, total, fixed))
    print(json.dumps(dict(arm=arm, values=length, calls=calls, instructions=total,
                         in_append_fixed=fixed if arm != "upb" else None)))
