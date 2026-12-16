"""Check the 17 count profiles, generated change and executable text sections."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
from common import measure


def file_hash(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def section(path):
    listing = subprocess.check_output(["readelf", "-SW", path], text=True)
    match = re.search(r"\.text\s+PROGBITS\s+\S+\s+(\S+)\s+(\S+)", listing)
    offset, size = (int(value, 16) for value in match.groups())
    text = Path(path).read_bytes()[offset:offset+size]
    assert len(text) == size
    return dict(file_sha256=file_hash(path), text_sha256=hashlib.sha256(text).hexdigest(), bytes=size)


def capture():
    before = Path("base-generated.rs").read_text()
    after = Path("natural-generated.rs").read_text()
    change = "    #[inline]\n    pub fn set_ids"
    assert after.count(change) == 1
    assert after.replace(change, "    pub fn set_ids") == before
    results = {}
    for name in ("base", "natural"):
        window = Path(name+".suite.cg").read_text()
        cost = int(re.search(r"^totals: (\d+)$", window, re.M)[1])
        assert cost > 0 and f"summary: {cost}\n" in window and "suite::unrelated" in window
        results[name] = {
            "generated": file_hash(name+"-generated.rs"),
            "counting": file_hash(name+".alloc"),
            "other_setters": cost,
            "mixed": section(name+".time"),
            "suite": section(name+".suite"),
            "default": section("full/"+name+".time"),
            "isolated": section("full/"+name+".isolated"),
        }
    Path("results.json").write_text(json.dumps(results, indent=2)+"\n")


if not __debug__:
    raise SystemExit("Run without -O")
if "--capture" in sys.argv:
    capture()
base, trial = [json.loads(Path(key+".json").read_text()) for key in ("base", "natural")]
assert set(base) == set(trial) == set(measure.CASES)
for case in measure.CASES:
    a, b = base[case], trial[case]
    for row in (a, b):
        lower, upper = row["totals"]
        assert (upper-lower)/500 == row["instructions"] > 0
    print(f"{case:14} Ir {a['instructions']:g}/{b['instructions']:g}  "
          f"calls {a['calls']:g}/{b['calls']:g}  bytes {a['bytes']:g}/{b['bytes']:g}")

saved = json.loads(Path("results.json").read_text())
a, b = saved["base"], saved["natural"]
for key in ("mixed", "suite", "default", "isolated"):
    left, right = a[key]["bytes"], b[key]["bytes"]
    print(f"{key:15} .text {left}/{right}  {right/left-1:+.3%}")
print("Unrelated setter group, instructions", a["other_setters"], b["other_setters"])
print("Isolated .text identical", a["isolated"]["text_sha256"] == b["isolated"]["text_sha256"])

if "--capture" not in sys.argv:
    paired = json.loads(Path("paired.json").read_text())["sha256"]
    crossover = json.loads(Path("full/hashes.json").read_text())
    for arm, label in (("base", "base"), ("natural", "new")):
        data = saved[arm]
        assert data["mixed"]["file_sha256"] == paired[label+".time"]
        assert data["counting"] == paired[label+".alloc"]
        assert data["default"]["file_sha256"] == crossover[arm+".time"]
        assert data["isolated"]["file_sha256"] == crossover[arm+".isolated"]
    traces = [json.loads((path / (arm+".time.asm.json")).read_text())
              for path in (Path("."), Path("full")) for arm in ("base", "natural")]
    for key in traces[0]:
        print(key, "same normalized assembly",
              len({trace[key]["normalized_sha256"] for trace in traces}) == 1)
