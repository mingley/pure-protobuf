"""Keep caller counts from both Callgrind windows, separate from instruction cost."""
import hashlib
import json
from pathlib import Path
import re

EDGE = re.compile(r"^cfn=bytes::bytes::shared_(clone|drop)'([^'\n]+).*\ncalls=(\d+) ", re.M)
CASES = ("inputsingle16", "sharesingle16", "shareeight16")


def counts(path):
    edges = {"clone": {}, "drop": {}}
    for op, caller, n in EDGE.findall(path.read_text()):
        edges[op][caller] = edges[op].get(caller, 0) + int(n)
    return edges


def save():
    results = {}
    for build in ("base", "trial"):
        signature = hashlib.sha256(Path(build + ".time").read_bytes()).hexdigest()
        results[build] = {"sha256": signature}
        for case in CASES:
            folder = Path("profiles", case)
            if hashlib.sha256((folder / (build + ".time")).read_bytes()).hexdigest() != signature:
                raise ValueError("profile executable mismatch")
            results[build][case] = {
                str(n): counts(folder / f"{build}-{n}.cg") for n in (500, 1000)
            }
    Path("profiles/calls.json").write_text(json.dumps(results, indent=2, sort_keys=True) + "\n")


def report(meta):
    results = json.loads(Path("profiles/calls.json").read_text())
    for build in ("base", "trial"):
        if results[build]["sha256"] != meta["sha256"][build + ".time"]:
            raise ValueError("profile and timing builds differ")
        for case in CASES:
            sample = results[build][case]
            values = []
            for operation in ("clone", "drop"):
                low, high = (sample[str(n)][operation] for n in (500, 1000))
                if not low or {k: 2 * v for k, v in low.items()} != high:
                    raise ValueError(f"missing or inconsistent {operation} counts in {case}")
                values.append(sum(high.values()) / 1000)
            print(build, case, "shared clone and drop calls per operation", *values)


if __name__ == "__main__":
    save()
