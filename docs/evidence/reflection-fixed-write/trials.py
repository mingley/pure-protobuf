"""Inspect exploratory patches against 5162c35 and their primary instruction costs."""
import gzip
import json
from pathlib import Path
import sys

from check import GUARDS, KEYS, TARGETS, direction, orders, paired, validate

study = Path(__file__).resolve().parent
trials = json.loads(gzip.decompress((study / "trials.json.gz").read_bytes()))
if len(sys.argv) == 2 and sys.argv[1] in trials:
    print(trials[sys.argv[1]]["patch"], end="")
    sys.exit()
if not __debug__ or len(sys.argv) != 1:
    sys.exit("usage: python3 -B trials.py [" + " | ".join(trials) + "]")

baseline = json.loads((study / "current.json").read_text())
assert len(baseline) == 156
for name, data in trials.items():
    rows = data["costs"]
    assert list(rows) == list(baseline)
    for k, (size, ir, calls, total) in rows.items():
        n, old, count, requested = baseline[k]
        assert size == n and min(ir, old) > 0 and calls <= count and total <= requested
    change = {k: 100 * (row[1] / baseline[k][1] - 1) for k, row in rows.items()}
    print(name, "Ir change on 256 words and doubles",
          *(f"{change[k]:+.2f}%" for k in ("words/reuse", "double/reuse")),
          "controls above 1%", {k: round(v, 3) for k, v in change.items() if v > 1})
    if "samples" in data:
        runs = data["samples"]
        validate(runs, baseline)
        for config, blocks in runs.items():
            for key in (*TARGETS, *GUARDS):
                if key in blocks[0]["base"]:
                    print(config, key, direction(blocks, key), "CPU base/trial and repeat/trial",
                          *(f"{paired(blocks, key, side, 'trial'):.3f}" for side in ("base", "repeat")))
    screens = {}
    if "minimal_screen" in data:
        screens["screen"] = data["minimal_screen"]
    if name == "payload":
        screens["replay"] = json.loads(gzip.decompress((study / "screen.json.gz").read_bytes()))
    for label, samples_by_config in screens.items():
        assert set(samples_by_config) == {"minimal.0", "minimal.1"}
        for config, runs in samples_by_config.items():
            for run, order in zip(runs, orders(), strict=True):
                assert tuple(run) == order
                for samples in run.values():
                    assert tuple(samples) == KEYS
                    for k, stat in samples.items():
                        assert stat[0] == baseline[k][0] and min(stat[1:]) > 0
            for key in KEYS:
                print(label, config, key, direction(runs, key),
                      *(f"{paired(runs, key, side, 'trial'):.3f}" for side in ("base", "repeat")))
