"""Exercise the SV-09e load binary on smaller worker stacks, including failures."""
import json
from pathlib import Path
import subprocess
import sys

if len(sys.argv) != 3:
    raise SystemExit("use stacks.py PATH_TO_RUN_PY CPU")
driver, cpu = sys.argv[1:]
for kib in (104, 108, 112, 128):
    for route in ("single", "router"):
        for role in ("base", "candidate"):
            args = [sys.executable, "-B", driver, "check", role,
                    "--client", cpu, "--server", cpu, "--n", "4", "--dispatch", route,
                    "--stack-size", str(kib * 1024)]
            if kib < 112:
                args.extend(["--timeout-us", "0", "--op", "burst"])
            check = subprocess.run(args, capture_output=True, text=True, timeout=35)
            rows = list(map(json.loads, check.stdout.splitlines()))
            overflow = "has overflowed its stack" in check.stderr
            if check.returncode:
                if not overflow:
                    raise RuntimeError(check.stderr)
            else:
                assert not overflow and len(rows) == (1 if kib < 112 else 6)
            print(json.dumps(dict(kib=kib, dispatch=route, role=role, code=check.returncode,
                                  overflow=overflow, complete=rows)), flush=True)
