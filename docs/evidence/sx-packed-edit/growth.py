"""Count realloc calls from growing the copied u32 vectors in each profile."""
import csv
from pathlib import Path
import sys

root = Path(sys.argv[1])
sys.path.insert(0, str(root / "sxtools"))
from flame import frames_for

writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["input", "build", "operations", "realloc_calls", "inclusive_instructions"])
for source in ("slice", "shared"):
    for build in ("base", "trial", "prost"):
        profile = root / f"{build}-large-{source}-warm-edit.cg"
        lines = profile.read_text().splitlines()
        growth = "<alloc::raw_vec::RawVec<u32>>::grow_one"
        window = "sx_large_decode::record_window"
        calls = 0
        for i, line in enumerate(lines):
            if line.startswith("cfn=realloc'") and growth in line and window in line:
                count = lines[i+1].split()[0]
                assert count.startswith("calls="), count
                calls += int(count.split("=")[1])
        ir = sum(cost for stack, cost in frames_for(profile).items()
                 if stack[-1] == "realloc" and growth in stack)
        if not calls or not ir:
            raise ValueError(f"Missing u32 growth stacks in {profile}")
        writer.writerow([source, build, 8, calls, ir])
