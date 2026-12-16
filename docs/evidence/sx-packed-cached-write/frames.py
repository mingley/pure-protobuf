"""Recover exclusive frame costs from the PK-14y Callgrind files."""
from collections import Counter
from pathlib import Path
import json
import re
import sys

prior = Path("docs/evidence/sx-packed-write-traffic")
widths = ["again", "shared-again", "rewrite", "shared-rewrite"]


def frames(path):
    text = path.read_text()
    total = int(re.search(r"^summary: (\d+)$", text, re.M)[1])
    assert total and f"totals: {total}\n" in text and "events: Ir" in text
    costs, calls = Counter(), Counter()
    edge = False
    for line in text.splitlines():
        if line.startswith("fn="):
            name = line[3:].split("'")[0]
        elif line.startswith("cfn="):
            callee = line[4:].split("'")[0]
        elif line.startswith("calls="):
            calls[callee] += int(line[6:].split()[0])
            edge = True
        elif line.startswith("0 "):
            # The cost after calls= is inclusive. Count each instruction once.
            if not edge:
                costs[name] += int(line[2:])
            edge = False
    assert sum(costs.values()) == total
    return total, costs, calls


def table(root):
    result = {}
    for role in ("base", "trial", "prost"):
        for sub in ("", "stages"):
            rows = (prior / sub / f"sx-{role}.jsonl").read_text().splitlines()
            assert len(rows) == (8 if sub else 53)
            for row in map(json.loads, rows):
                fixture, mode, _, _, ir, *_ = row
                path = root / sub / f"{role}-{fixture}-{mode}.cg"
                total, costs, calls = frames(path)
                assert total == ir
                if role != "prost" and fixture.startswith("numbers-") and mode in (
                        "shared-warm-edit", "shared-warm-forward"):
                    result[role, fixture + "-" + mode] = (total, costs, calls)
        data = json.loads((prior / "widths" / f"{role}.json").read_text())
        assert len(data) == 23
        peer = "prost" if role == "prost" else "pbrs"
        for mode, row in data.items():
            path = root / "widths" / ("base" if role == "prost" else role) / f"{peer}-{mode}.cg"
            total, costs, calls = frames(path)
            assert total == 8 * row["ir"]
            if mode in widths and role != "prost":
                result[role, mode] = (total, costs, calls)
    return result


def report(data):
    items = ["codec_pbrs::write_pbrs"] + [
        f"<pbrs::packed::Packed<pbrs::packed::{kind}>>::packed_bytes"
        for kind in ("VarintU32", "VarintU64", "ZigZag64")]
    print("mode,total,writer,u32,u64,zigzag64,other,base_calls,trial_calls")
    for role, mode in data:
        if role != "base":
            continue
        a, left, ca = data[role, mode]
        b, right, cb = data["trial", mode]
        diff = [(right[k] - left[k])/8 for k in items]
        calls = [sum(c[k] for k in items[1:])/8 for c in (ca, cb)]
        print(mode, (b-a)/8, *diff, (b-a)/8 - sum(diff), *calls, sep=",")


if __name__ == "__main__":
    report(table(Path(sys.argv[1])))
