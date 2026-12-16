"""Compare the 17 raw Callgrind windows and counting-allocator samples."""
import json
from pathlib import Path
from common import measure

if not __debug__:
    raise SystemExit("Run without -O")
base, trial = (json.loads(Path(f"{arm}.json").read_text()) for arm in ("base","new"))
assert set(base) == set(trial) == set(measure.CASES)
print("case             Ir base/new   allocation calls   bytes")
for case in measure.CASES:
    left, right = base[case], trial[case]
    for row in (left, right):
        a, b = row["totals"]
        assert (b - a) / 500 == row["instructions"] > 0
        assert row["calls"] >= 0 and row["bytes"] >= 0
    print(f"{case:14} {left['instructions']:5g}/{right['instructions']:<5g}"
          f"  {left['calls']:4g}/{right['calls']:<4g}     "
          f"{left['bytes']:5g}/{right['bytes']:<5g}")

if Path("hashes.json").exists():
    meta = json.loads(Path("hashes.json").read_text())
    old, current, candidate = (meta[key] for key in ("previous_default_build", "base", "new"))
    assert current["features"] == candidate["features"]
    assert old["features"] != current["features"]
    for name in ("pbrs/codec_cases.rs", "prost/cases.rs",
                 "src/tests/proof/codec_benchmark/Cargo.lock",
                 "src/tests/proof/codec_benchmark/src/main.rs"):
        assert old[name] == current[name] == candidate[name]
    assert old["src/src/packed.rs"] == current["src/src/packed.rs"]
    hashes = json.loads(Path("paired.json").read_text())["sha256"]
    assert all((current if k.startswith("base.") else candidate)[k] == v
               for k, v in hashes.items())
    prior = Path(__file__).resolve().parent.parent / "packed-setter-20261216/paired.json"
    published = json.loads(prior.read_text())
    assert all(old[k] == published["sha256"][k] for k in ("new.time", "new.alloc"))
    assert all(old[k] == published["source"]["new"][k] for k in (
        "src/src/packed.rs", "src/tests/proof/codec_benchmark/Cargo.toml",
        "src/tests/proof/codec_benchmark/src/main.rs", "src/tests/proof/codec_benchmark/Cargo.lock"
    ))
