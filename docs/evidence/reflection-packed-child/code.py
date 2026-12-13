"""Compare the bodies of two control functions, ignoring relocation addresses."""
from pathlib import Path
import json
import re
from subprocess import check_output


def inspect(binary, suffix):
    symbols = check_output(["nm", "-CS", binary], text=True)
    line, = (line for line in symbols.splitlines() if line.endswith(suffix))
    start, size = (int(n, 16) for n in line.split()[:2])
    text = check_output(["objdump", "-Cd", "--no-show-raw-insn", f"--start-address={start}",
                         f"--stop-address={start + size}", binary], text=True)
    body = []
    for line in text.splitlines():
        match = re.match(r"^\s*[0-9a-f]+:\s+(.*)$", line)
        if match:
            raw = match[1].split("#")[0].strip()
            # Leave local branch labels, drop absolute code addresses and
            # RIP-relative displacements. This does not compare callees.
            clean = re.sub(r"-?0x[0-9a-f]+\(%rip\)", "OFFSET(%rip)", raw)
            body.append(re.sub(r"\s+[0-9a-f]+ <", " <", clean))
    assert len(body) > 30
    return {"start": hex(start), "bytes": size, "instructions": len(body)}, body


report = {}
for name, suffix in {
    "encode": "Serialize>::encode::<alloc::vec::Vec<u8>>",
    "compute_size": "<pbrs::dynamic::DynamicMessage>::compute_size",
}.items():
    entries = report[name] = {}
    for debug in (1, 0):
        old, new = f"current.{debug}", f"growth.{debug}"
        entries[old], before = inspect(old, suffix)
        entries[new], after = inspect(new, suffix)
        entries[f"same_after_normalization.{debug}"] = before == after
Path("code.json").write_text(json.dumps(report, indent=2) + "\n")
