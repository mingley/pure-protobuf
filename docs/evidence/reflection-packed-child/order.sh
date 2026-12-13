#!/usr/bin/env bash
# Keep all 52 fixtures and the very same executables. Swap two data
# files with equal-length case names and identical batch settings.
set -euo pipefail
test -f probe/src/main.rs
mkdir late
cp profile.py cases.fds *.bin late/
cp child-words.bin late/control-2-2.bin
cp control-2-2.bin late/child-words.bin
for label in "$@"; do
    cp "$label.1" "$label.alloc" late/
done
cd late
python3 -B profile.py "$@"
python3 -B - "$@" <<'PY'
import json,sys
from pathlib import Path
swap={"child-words":"control-2-2","control-2-2":"child-words"}
for name in sys.argv[1:]:
    expected=json.loads(Path(f"../{name}.json").read_text())
    raw=json.loads(Path(f"{name}.json").read_text())
    ordered={}
    for key,before in expected.items():
        case,op=key.split("/")
        after=raw[swap.get(case, case)+"/"+op]
        assert before[0]==after[0] and before[2:]==after[2:],key
        ordered[key]=after
    Path(f"../{name}-last.json").write_text(json.dumps(ordered)+"\n")
PY
