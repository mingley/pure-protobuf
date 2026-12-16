"""Profile the same generated deep-copy executables outside timed runs."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory

from cross import SIZES


def run(*args):
    return subprocess.check_output(args, text=True)


def profile(root):
    for build in (1, 2):
        d = root / f"build-{build}"
        for arm in ("base", "fast"):
            binary = d/"bytes"/arm/"time"
            # Keep the actual loop addresses, including both exit targets.
            asm = run("objdump", "-Cd", "--no-show-raw-insn", binary)
            body = asm.split("<pbrs::runtime::layout::clone_array>:\n")[1].split("\n\n")[0]
            lines = [line.split("<")[0].strip() for line in body.splitlines()]
            i, = [i for i, line in enumerate(lines) if re.search(r"cmpb\s+\$0x8,\(%rsi\)", line)]
            loop = [" ".join(line.split()) for line in lines[i:i+7]]
            if not loop[-1].endswith("jne " + loop[0].split(":")[0]):
                raise ValueError("check the empty-header loop on this toolchain")
            rows = []
            for name in SIZES:
                src = d/("bytes" if name.startswith("b") else "extras")/"data"/name
                count = list(map(int, run(binary.parent/"count", src, "read", "8").split()))
                with TemporaryDirectory() as out:
                    path = Path(out)/"branch.cg"
                    run("valgrind", "--tool=callgrind", "--quiet", "--branch-sim=yes",
                        "--collect-atstart=no", "--toggle-collect=*record_window*",
                        "--compress-pos=no", "--compress-strings=no", "--separate-callers=32",
                        f"--callgrind-out-file={path}", binary, src, "read", "8", "profile")
                    data = path.read_text()
                events = re.search(r"^events: (.*)", data, re.M)[1].split()
                totals = re.search(r"^summary: (.*)", data, re.M)[1].split()
                if events != ["Ir", "Bc", "Bcm", "Bi", "Bim"] or len(count) != 3:
                    raise ValueError("unexpected profile format")
                rows.append(dict(case=name, requests=count[0], bytes=count[1], frees=count[2],
                                 **dict(zip(events, map(int, totals), strict=True))))
            print(json.dumps(dict(build=build, arm=arm, loop=loop, rows=rows,
                                  binary=hashlib.sha256(binary.read_bytes()).hexdigest())))


if __name__ == "__main__":
    profile(Path(sys.argv[1]))
