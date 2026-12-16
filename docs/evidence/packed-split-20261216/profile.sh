set -euo pipefail
arm=${1:?binary stem}
valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
  --compress-pos=no --compress-strings=no --separate-callers=12 --callgrind-out-file="$arm.cg" \
  "./$arm.time" pbrs constset 16 1000
python3 -B flame.py "$arm.cg"
python3 -B - "$arm" <<'PY'
from measure import CASES, sample
import json,sys
arm=sys.argv[1]
data={}
for case in CASES:
    cpu=sample(arm,"pbrs",case,"cpu",0)
    alloc=sample(arm,"pbrs",case,"alloc",0)
    ir=[sample(arm,"pbrs",case,"ir",i)[-1] for i in (0,1)]
    row={"cpu":int(cpu[1])/cpu[0],
         "allocations":int(alloc[3])/alloc[0],"bytes":int(alloc[4])/alloc[0],
         "instructions":(ir[1]-ir[0])/500,"totals":ir}
    print(case,round(row["cpu"],2),row["instructions"],row["allocations"],flush=True)
    data[case]=row
with open(arm+".json","w") as f:
    json.dump(data,f,indent=1)
    f.write("\n")
PY
