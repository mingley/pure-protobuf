"""Check generated APIs and capture a Callgrind profile for the measured window."""
import argparse
import json
from pathlib import Path
import subprocess

cases = {"node1": 1000000, "node4": 250000, "node8": 150000, "envelope": 350000,
         "parse4": 125000, "read4": 80000, "duplicate": 100000, "forward4": 100000}

def run(arm, case, peer, n, cg=None, graph=False):
    opts = []
    if cg:
        opts = ["valgrind","--quiet", "--tool=callgrind", "--compress-pos=no",
                "--compress-strings=no", "--collect-atstart=no",
                "--toggle-collect=pbrs_codec_proof::measure*",
                f"--callgrind-out-file={cg}"]
        if graph:
            opts.append("--separate-callers=12")
    row = subprocess.check_output([*opts,f"./{arm}",case,peer,str(n)], text=True)
    if cg:
        total, = [int(s.split()[1]) for s in cg.read_text().splitlines() if s.startswith("totals:")]
        assert total > 0, f"Missing measure() in {cg}"
        if graph:
            subprocess.run(["python3","-B","flame.py",str(cg)], check=True)
        cg.unlink()
        return total
    return [int(v)/n for v in row.strip().split(",") if v]

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('arm')
    parser.add_argument('--peer', default='pbrs')
    args = parser.parse_args()
    arm = args.arm
    peer = args.peer
    rows = {}
    for case in cases:
        args_ = arm,case,peer
        n = 1000
        vals = [run(*args_,i,Path(arm+'.cg'),case=='node4' and i==n) for i in (n,2*n)]
        # Warm-up inside measure accounts for n/10 more calls
        ir = (vals[1] - vals[0]) / (n+n//10)
        cpu,wall = run(*args_,cases[case])
        row = dict(arm=arm,peer=peer,case=case,cpu_ns=cpu,wall_ns=wall,instructions=ir,counts=vals)
        rows[case] = row
        print(case, cpu, ir, flush=True)
    Path(arm+'-'+peer+'.json').write_text(json.dumps(rows,indent=2)+"\n")
