"""Longer four-process control blocks using the same packed and byte readers."""
from contextlib import redirect_stdout
from pathlib import Path
import json
import sys

sys.path[:0] = ["docs/evidence/kernel-packed-decode", "docs/evidence/kernel-byte-headers"]
import timing

PACKED = timing.SIZES.copy()
import bytes_timing

BYTES = timing.SIZES.copy()


def run(d, schema, names, scope):
    multiplier = 3 if scope == "short" else 4
    if not names:
        return
    prior = PACKED if schema == "ordinary" else BYTES
    timing.SIZES = {key: multiplier * prior[key] for key in names}
    folder = d / schema / scope
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "sizes.json").write_text(json.dumps(timing.SIZES) + "\n")
    cpu = Path("/sys/fs/cgroup/cpu.stat")
    (folder / "pre").write_text(cpu.read_text())
    with (folder / "timing.jsonl").open("w") as out, redirect_stdout(out):
        timing.measure(d if schema == "ordinary" else d / "bytes")
    (folder / "post").write_text(cpu.read_text())
    timing.report(folder)


if __name__ == "__main__":
    root = Path(sys.argv[1])
    scope = sys.argv[4] if len(sys.argv) == 5 else "controls"
    assert scope in ("controls", "additional", "short")
    run(root, "ordinary", sys.argv[2].split(), scope)
    run(root, "bytes", sys.argv[3].split(), scope)
