"""Recheck each CPU and tail difference against two runs of the same baseline."""
from itertools import permutations
from runpy import run_path

capture = run_path("docs/evidence/reflection-json-names/capture.py")
shared, timed = capture["shared"], capture["timed"]
first = shared["load"]("data.json.gz")
cpu = first["trials"][0]["cpu"]
data = dict(binaries=first["binaries"], cpu=cpu, start=shared["counters"](), blocks=[])
for step, order in enumerate(permutations(("before", "after", "again"))):
    block = dict(reads={}, lookup={})
    for role in order:
        arm = "before" if role == "again" else role
        direction = "forward" if step % 2 else "reverse"
        block["reads"][role] = timed(cpu, f"./{arm}/clocked", direction)
        block["lookup"][role] = timed(cpu, f"./{arm}/index-clocked", "google", "maps")
    data["blocks"].append(block)
    print(order, flush=True)
data["end"] = shared["counters"]()
shared["save"]("recheck.json.gz", data)
