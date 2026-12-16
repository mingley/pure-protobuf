"""Check UK-07x/y allocation and instruction captures from the repository root."""
from hashlib import sha256
import json
from pathlib import Path
import re
from runpy import run_path
import sys

from controls import SIZES, heap_rows

E = Path("docs/evidence")
CASES = {"bytes": set(dict(run_path(str(E / "kernel-byte-headers/fixtures.py"))["cases"]())),
         "numeric": set(dict(run_path(str(E / "kernel-packed/cases.py"))["fixtures"]())),
         "extras": set(SIZES)}
PROFILE = set(("b1-8 b2-8 b8-8 b16-8 b32-8 b256-8 b1024-8 b1-0 b16-0 b1024-0 b32-512 "
               "s8-12 s32-12 labels8 labels32 single empty scalar f2-256 mixed-256").split())
HEAP = "requests bytes live usable cleared usable_after peak".split()
MODES = ("parse", "clone")
ROLES = ("base", "fast")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def pins(folder):
    # Archived results contain digests only. In a build directory verify every file too.
    expected = {"peer", "bytes/desc", "numeric/desc"}
    expected.update(f"{s}/{r}/{t}" for s in ("bytes", "numeric")
                    for r in ROLES for t in ("time", "count", "heap"))
    hashes = {}
    for line in (folder / "pins.sha256").read_text().splitlines():
        digest, path = line.split("  ")
        require(re.fullmatch("[0-9a-f]{64}", digest) and path not in hashes, line)
        hashes[path] = digest
    require(hashes.keys() == expected and len(set(hashes.values())) == len(expected), folder)
    live = any((folder / p).exists() for p in expected)
    if live:
        for path, digest in hashes.items():
            require(sha256((folder / path).read_bytes()).hexdigest() == digest, path)
    print(folder.parent.name, folder.name, "15 SHA-256", "files verified" if live else "pins only")
    return hashes


def counters(folder, mode, role):
    result = {}
    for suite, cases in CASES.items():
        data = {}
        for line in (folder / suite / f"{role}.heap").read_text().splitlines():
            key, *values = line.split()
            require(key not in data and len(values) == 14, line)
            pairs = heap_rows(" ".join(values[:7]) + "\n" + " ".join(values[7:]), 14)
            data[key] = dict(zip(HEAP, pairs[MODES.index(mode)], strict=True))
        require(data.keys() == cases, (folder, suite, role))
        if suite != "extras":
            seen = set()
            for line in (folder / suite / f"{role}.jsonl").read_text().splitlines():
                row = json.loads(line)
                key = row.pop("case")
                require(key not in seen and row.pop("op") == mode, line)
                seen.add(key)
                keys = {"requests", "bytes", "frees"}
                if key in PROFILE:
                    keys.add("instructions")
                require(row.keys() == keys, line)
                for k, v in row.items():
                    scale = 8 if k == "instructions" else 1
                    require(type(v) in (float, int) and v > 0 and v * scale == int(v * scale), line)
                stats = data[key]
                require(row["frees"] <= row["requests"] == stats["requests"]
                        and row["bytes"] == stats["bytes"], line)
                stats.update({k: v for k, v in row.items() if k not in stats})
            require(seen == cases, (folder, suite, role))
        result.update({f"{suite}/{k}": v for k, v in data.items()})
    return result


def check(folder, mode):
    hashes = pins(folder)
    old, new = (counters(folder, mode, role) for role in ROLES)
    print("case, before → after (requests, requested bytes, peak, cleared, usable after clear, instructions)")
    for key in ("bytes/b1024-8", "bytes/b1024-0", "numeric/mixed-256", "extras/unique1024",
                "extras/draw16", "extras/split1024"):
        print(key, *(f"{old[key][m]}→{new[key][m]}" for m in
                     ("requests", "bytes", "peak", "cleared", "usable_after", "instructions") if m in old[key]))
    for metric in HEAP + ["frees", "instructions"]:
        pairs = [(key, row[metric], new[key][metric]) for key, row in old.items() if metric in row]
        count = {"frees": 109, "instructions": 21}.get(metric, 122)
        require(len(pairs) == count, metric)
        increases = [f"{k} {a}→{b} (+{b/a-1:.3%})" for k, a, b in pairs if b > a]
        lower = sum(b < a for _, a, b in pairs)
        print(metric, f"{lower}/{count} lower, {len(increases)} higher", *increases, sep=" ")
    return hashes


def main(root):
    groups = [root] if (root / "parse").is_dir() else [root / g for g in ("first", "repeat")]
    reference = {}
    for group in groups:
        for mode in MODES:
            hashes = check(group / mode, mode)
            for key in ("bytes/desc", "numeric/desc", "peer"):
                name = mode if key == "peer" else key
                require(reference.setdefault(name, hashes[key]) == hashes[key], (group, key))
        # Both drivers run the same parse-then-clone meter. Check the unused
        # half against its corresponding profile and count each case once.
        for suite in CASES:
            for role in ROLES:
                path = Path(suite) / f"{role}.heap"
                a, b = ((group / mode / path).read_bytes() for mode in MODES)
                require(a == b, (group, "inconsistent heap copies", path))
    require(reference["parse"] != reference["clone"], "reused C comparator")


if __name__ == "__main__":
    main(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent)
