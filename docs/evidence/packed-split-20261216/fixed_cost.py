"""Capture full-loop instruction deltas for the identical fixed32 replacement drivers."""
import itertools
import json
from pathlib import Path
import re
import subprocess
import sys
arm = sys.argv[1]
data = {}
for name, count in itertools.product(("copy","move","refill"),(16,256)):
    totals = []
    for n in (8,16):
        subprocess.check_call(["valgrind","--quiet","--tool=callgrind","--callgrind-out-file=last.fixed",f"./{arm}.fixed","pbrs",name,str(count),str(n)],stdout=subprocess.DEVNULL)
        total = int(re.search(r"^totals: (\d+)$",Path("last.fixed").read_text(),re.M)[1])
        totals.append(total)
    data[name+str(count)] = dict(totals=totals, instructions=(totals[1]-totals[0])/(64*8))
Path(arm+"-fixed.json").write_text(json.dumps(data,indent=1)+"\n")
