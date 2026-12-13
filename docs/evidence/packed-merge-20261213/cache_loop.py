"""Check whether the linked benchmark changed the cached 256-ID sum loop."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent


def inspect(binary):
    with tempfile.TemporaryDirectory() as tmp:
        file = Path(tmp) / "trace"
        subprocess.run([
            "valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
            "--toggle-collect=packed_window", "--dump-instr=yes", "--compress-strings=no",
            "--compress-pos=no", "--separate-callers=32", "--callgrind-out-file=" + str(file),
            "./" + binary, "pbrs", "cachedblend", "256", "1000",
        ], check=True, stdout=subprocess.DEVNULL)
        trace = file.read_text()
    # The loop folds four IDs per iteration. Callgrind gives the first
    # iteration a separate entry from the 63 taken branches per read.
    addresses = sorted(int(x, 16) for x in re.findall(r"^(0x\w+) 0 63000$", trace, re.M))
    if not addresses or any(f"{ip:#x} 0 1000\n" not in trace for ip in addresses):
        raise ValueError("unexpected vector loop")
    disassembly = subprocess.check_output([
        "objdump", "-d", f"--start-address={addresses[0]}", f"--stop-address={addresses[-1] + 2}",
        binary,
    ], text=True)
    code = [line.split("\t")[1].strip() for line in disassembly.splitlines()
            if re.match(r"^\s*[a-f0-9]+:\t", line)]
    if len(code) != len(addresses) or not code[-1].startswith("75 "):
        raise ValueError("unexpected loop body")
    total = int(re.search(r"^totals: (\d+)$", trace, re.M)[1])
    if f"summary: {total}\n" not in trace:
        raise ValueError("incomplete profile")
    return dict(sha256=hashlib.sha256(Path(binary).read_bytes()).hexdigest(),
                total=total, address=hex(addresses[0]), instructions=code)


def report(folder):
    data = json.loads((folder / "cache-loop.json").read_text())
    hashes = json.loads((folder / "paired.json").read_text())["sha256"]
    for binary in ("base.time", "trial.time"):
        row = data[binary]
        if row["sha256"] != hashes[binary]:
            raise ValueError("unexpected executable")
        code = bytes.fromhex(" ".join(row["instructions"]))
        offset = int(row["address"], 16) % 64
        print(binary, row["total"], "instructions in 1000 reads, loop offset", offset,
              "length", len(code), "spans", 1 + (offset + len(code) - 1) // 64, "64-byte regions")
    print("Same loop bytes", data["base.time"]["instructions"] == data["trial.time"]["instructions"])


if __name__ == "__main__":
    if sys.argv[1:] == ["--capture"]:
        with open("cache-loop.json", "x") as f:
            json.dump({k: inspect(k) for k in ("base.time", "trial.time")}, f, indent=2)
            f.write("\n")
        report(Path.cwd())
    elif len(sys.argv) == 1:
        report(HERE / "generated")
    else:
        report(Path(sys.argv[1]))
