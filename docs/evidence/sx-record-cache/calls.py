"""Save instruction attribution from the eight windows behind each profile."""
from pathlib import Path
import json
import sys

sys.path.insert(0, str(Path.cwd()))
from flame import frames_for

roles = ("base", "trial", "split", "inline15", "inline16")
modes = ("write", "rewrite", "first", "again", "mixed")


def attribution(path):
    frames = frames_for(path)
    own = frames.copy()
    for stack, cost in frames.items():
        if len(stack) > 1:
            own[stack[:-1]] -= cost

    def total(fn, table):
        return sum(v for k, v in table.items() if k[-1].endswith("::" + fn)) / 8

    return dict(
        recorded=frames[("codec_pbrs::record_window",)] / 8,
        writer_self=total("write_pbrs", own),
        packed_bytes_self=total("packed_bytes", own),
        prepare_inclusive=total("prepare_32bit_bytes", frames),
    )


report = {
    role: {m: attribution(Path(role, f"pbrs-{m}.cg")) for m in modes}
    for role in roles
}
print(json.dumps(report, indent=2))
