set -euo pipefail
arm=$1
sed 's/generated setter, 16 int64 IDs/1 int64 ID via ids_mut and push/' flame.py >push_flame.py
valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
  --compress-pos=no --compress-strings=no --separate-callers=12 --callgrind-out-file="$arm.cg" \
  "./$arm.time" pbrs push 1 1000 >/dev/null
python3 -B push_flame.py "$arm.cg"
python3 -B - "$arm" <<'PY'
from measure import CASES, sample
import json, sys
arm = sys.argv[1]
data = {}
for case in CASES:
    alloc = [sample(arm, "pbrs", case, "alloc", i) for i in (0,1)]
    assert alloc[0] == alloc[1]
    ir = [sample(arm, "pbrs", case, "ir", i)[-1] for i in (0,1)]
    n, _, _, calls, size, _ = alloc[0]
    row = dict(calls=int(calls)/n, bytes=int(size)/n, instructions=(ir[1]-ir[0])/500, totals=ir)
    data[case] = row
    print(case, row["instructions"], row["calls"], row["bytes"], flush=True)
with open(arm + ".json","w") as f:
    json.dump(data, f, indent=1)
    f.write("\n")
PY
