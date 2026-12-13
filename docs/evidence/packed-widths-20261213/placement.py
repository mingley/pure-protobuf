"""Compare validation code and confirm which functions a negative parse actually uses."""
import hashlib
import json
from pathlib import Path
import re
from subprocess import check_output
from tempfile import TemporaryDirectory


def symbol(binary, name):
    table = check_output(["nm", "-S", "-C", binary], text=True)
    address, size = re.search(r"^(\w+) (\w+) t pbrs::wire::" + name + "$", table, re.M).groups()
    offset, n = int(address, 16), int(size, 16)
    dump = check_output(["objdump", "-d", "-w", f"--start-address={offset}",
                         f"--stop-address={offset+n}", binary], text=True)
    code = b"".join(bytes.fromhex(line.split("\t")[1]) for line in dump.splitlines() if "\t" in line)
    if len(code) != n:
        raise ValueError(f"incomplete function {name}")
    return dict(start=hex(offset), offset_mod_64=offset % 64, bytes=n,
                sha256=hashlib.sha256(code).hexdigest())


def calls(binary, case):
    with TemporaryDirectory() as temp:
        target = Path(temp) / "calls"
        check_output(["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                      "--toggle-collect=packed_window", "--compress-strings=no", "--separate-callers=32",
                      f"--callgrind-out-file={target}", binary, "pbrs", case, "256", "1000"])
        text = target.read_text()
    if not re.search(r"^totals: [1-9]\d*$", text, re.M):
        raise ValueError(f"missing counts for {case}")
    names = ("validate_bulk_16", "validate_mixed_runs", "bulk_decode_varints", "decode_wide_pair")
    return {name: sum(map(int, re.findall(
        r"^cfn=pbrs::wire::" + name + r".*packed_window.*\ncalls=(\d+)", text, re.M))) for name in names}


report = {}
for variant in ("base", "trial"):
    binary = Path("controls") / (variant + ".time")
    report[variant] = dict(sha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
                           validation=symbol(binary, "validate_bulk_16"),
                           mixed=symbol(binary, "validate_mixed_runs"),
                           parse_only=calls(binary, "negative"),
                           full_read=calls(binary, "readrange"))
print(json.dumps(report, indent=2))
